// Copyright 2024 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use fontdb::{Database, ID};
use svgtypes::FontFamily;

use super::{FontData, FontKey, FontResolver};
use crate::Font;

/// A [`FontResolver`] that selects fonts from a [`fontdb::Database`].
pub struct FontdbResolver {
    state: LazyLock<FontdbState, Box<dyn FnOnce() -> FontdbState + Send>>,
}

struct FontdbState {
    db: Arc<Database>,
    ids: Vec<ID>,
    keys: HashMap<ID, FontKey>,
}

impl FontdbState {
    fn new(db: Arc<Database>) -> Self {
        let ids: Vec<ID> = db.faces().map(|face| face.id).collect();
        let keys = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, FontKey(i as u64)))
            .collect();
        Self { db, ids, keys }
    }

    fn id(&self, key: FontKey) -> Option<ID> {
        self.ids.get(usize::try_from(key.0).ok()?).copied()
    }
}

impl FontdbResolver {
    /// Creates a resolver whose database is created by `load` when text first
    /// needs a font.
    ///
    /// If `load` panics, every later use of the resolver panics as well.
    pub fn new<D: Into<Arc<Database>>>(load: impl FnOnce() -> D + Send + 'static) -> Self {
        Self {
            state: LazyLock::new(Box::new(move || FontdbState::new(load().into()))),
        }
    }

    /// Creates a resolver that loads the system fonts when text first needs a
    /// font.
    #[cfg(feature = "system-fonts")]
    pub fn system() -> Self {
        Self::new(|| {
            let mut db = Database::new();
            db.load_system_fonts();
            db
        })
    }
}

impl Default for FontdbResolver {
    fn default() -> Self {
        Self::new(Database::new)
    }
}

impl std::fmt::Debug for FontdbResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FontdbResolver { .. }")
    }
}

impl FontResolver for FontdbResolver {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        let state = &*self.state;

        let mut name_list = Vec::new();
        for family in &font.families {
            name_list.push(match family {
                FontFamily::Serif => fontdb::Family::Serif,
                FontFamily::SansSerif => fontdb::Family::SansSerif,
                FontFamily::Cursive => fontdb::Family::Cursive,
                FontFamily::Fantasy => fontdb::Family::Fantasy,
                FontFamily::Monospace => fontdb::Family::Monospace,
                FontFamily::Named(s) => fontdb::Family::Name(s),
            });
        }

        // Use the default font as fallback.
        name_list.push(fontdb::Family::Serif);

        let query = fontdb::Query {
            families: &name_list,
            weight: fontdb::Weight(font.weight),
            stretch: font.stretch.into(),
            style: font.style.into(),
        };

        state
            .db
            .query(&query)
            .and_then(|id| state.keys.get(&id).copied())
    }

    fn select_fallback(&self, c: char, _: &Font, used: &[FontKey]) -> Option<FontKey> {
        let state = &*self.state;
        let base_face = state.db.face(state.id(*used.first()?)?)?;

        // A last-resort font maps every code point, so it is only used when no
        // other face has the character.
        let mut last_resort = None;
        for (i, face) in state.db.faces().enumerate() {
            let key = FontKey(i as u64);
            if used.contains(&key) {
                continue;
            }

            if base_face.style != face.style
                && base_face.weight != face.weight
                && base_face.stretch != face.stretch
            {
                continue;
            }

            match char_coverage(&state.db, face.id, c) {
                Coverage::Missing => {}
                Coverage::LastResort => {
                    last_resort.get_or_insert((key, face));
                }
                Coverage::Mapped => {
                    log_fallback(base_face, face);
                    return Some(key);
                }
            }
        }

        let (key, face) = last_resort?;
        log_fallback(base_face, face);
        Some(key)
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        let state = &*self.state;
        let id = state.id(key)?;

        // Share the font data if it is already in memory, otherwise copy it.
        match state.db.face_source(id)? {
            (fontdb::Source::Binary(data), index) => Some(FontData { data, index }),
            #[cfg(feature = "memmap-fonts")]
            (fontdb::Source::SharedFile(_, data), index) => Some(FontData { data, index }),
            #[allow(unreachable_patterns)]
            _ => state.db.with_face_data(id, |data, index| FontData {
                data: Arc::new(data.to_vec()),
                index,
            }),
        }
    }
}

fn log_fallback(base_face: &fontdb::FaceInfo, face: &fontdb::FaceInfo) {
    fn english_family(face: &fontdb::FaceInfo) -> &str {
        &face
            .families
            .iter()
            .find(|f| f.1 == fontdb::Language::English_UnitedStates)
            .unwrap_or(&face.families[0])
            .0
    }
    log::warn!(
        "Fallback from {} to {}.",
        english_family(base_face),
        english_family(face)
    );
}

enum Coverage {
    Missing,
    Mapped,
    /// Mapped by a last-resort font, such as macOS's `LastResort.otf`.
    LastResort,
}

#[inline(never)]
fn char_coverage(fontdb: &Database, id: ID, c: char) -> Coverage {
    // Unlike for the main fonts where we use skrifa's owned font abstraction,
    // here we just call `with_face_data` repeatedly so we don't need to call `to_vec`
    // for all fallback fonts.
    // TODO: Cache the charmaps of fallback candidates, building one for every lookup is expensive.
    fontdb
        .with_face_data(id, |data, face_index| {
            let font = skrifa::FontRef::from_index(data, face_index).ok()?;
            skrifa::charmap::Charmap::new(&font).map(c)?;
            Some(if is_last_resort(&font) {
                Coverage::LastResort
            } else {
                Coverage::Mapped
            })
        })
        .flatten()
        .unwrap_or(Coverage::Missing)
}

/// Format 13 maps ranges of code points to one glyph. The OpenType spec
/// describes it for last-resort fonts, which show a placeholder for every code point.
fn is_last_resort(font: &skrifa::FontRef) -> bool {
    use skrifa::raw::TableProvider;
    use skrifa::raw::tables::cmap::CmapSubtable;

    font.cmap()
        .ok()
        .and_then(|cmap| cmap.best_subtable())
        .is_some_and(|(_, _, subtable)| matches!(subtable, CmapSubtable::Format13(_)))
}
