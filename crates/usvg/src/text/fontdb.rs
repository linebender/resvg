// Copyright 2024 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use fontdb::{Database, ID};
use svgtypes::FontFamily;

use super::{FontData, FontKey, FontResolver};
use crate::Font;

/// A [`FontResolver`] that selects fonts from a [`fontdb::Database`].
///
/// With the `memmap-fonts` feature, the font files a tree uses stay mapped into memory while
/// the tree is alive. They must not be modified in that time: truncating one can crash the
/// process, and Windows may refuse to change or delete it.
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

            if !has_char(&state.db, face.id, c) {
                continue;
            }

            let base_family = base_face
                .families
                .iter()
                .find(|f| f.1 == fontdb::Language::English_UnitedStates)
                .unwrap_or(&base_face.families[0]);

            let new_family = face
                .families
                .iter()
                .find(|f| f.1 == fontdb::Language::English_UnitedStates)
                .unwrap_or(&face.families[0]);

            log::warn!("Fallback from {} to {}.", base_family.0, new_family.0);
            return Some(key);
        }

        None
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        let state = &*self.state;
        let id = state.id(key)?;

        // Share the font data if it is already in memory, otherwise map or copy the file.
        match state.db.face_source(id)? {
            (fontdb::Source::Binary(data), index) => Some(FontData { data, index }),
            #[cfg(feature = "memmap-fonts")]
            (fontdb::Source::SharedFile(_, data), index) => Some(FontData { data, index }),
            #[cfg(feature = "memmap-fonts")]
            (fontdb::Source::File(_), _) => map_file(state.db.face(id)?),
            #[allow(unreachable_patterns)]
            _ => state.db.with_face_data(id, |data, index| FontData {
                data: Arc::new(data.to_vec()),
                index,
            }),
        }
    }
}

/// Maps the file of a face into memory.
#[cfg(feature = "memmap-fonts")]
#[allow(unsafe_code)]
fn map_file(face: &fontdb::FaceInfo) -> Option<FontData> {
    // Mapping needs a mutable database, so use a temporary one with only this face.
    let mut db = Database::new();
    let id = db.push_face_info(face.clone());

    // SAFETY: This is only sound as long as nobody modifies the file while it is mapped,
    // which we cannot guarantee. If the file is changed in place, the font data changes
    // with it, and if it is truncated, reading the data can crash the process. The mapping
    // lives as long as the returned data, which is stored in the tree.
    let (data, index) = unsafe { db.make_shared_face_data(id)? };
    Some(FontData { data, index })
}

#[inline(never)]
fn has_char(fontdb: &Database, id: ID, c: char) -> bool {
    // Unlike for the main fonts where we use skrifa's owned font abstraction,
    // here we just call `with_face_data` repeatedly so we don't need to call `to_vec`
    // for all fallback fonts.
    // TODO: Cache the charmaps of fallback candidates, building one for every lookup is expensive.
    fontdb
        .with_face_data(id, |data, face_index| {
            let font = skrifa::FontRef::from_index(data, face_index).ok()?;
            skrifa::charmap::Charmap::new(&font).map(c)?;
            (!is_last_resort(&font)).then_some(())
        })
        .flatten()
        .is_some()
}

fn is_last_resort(font: &skrifa::FontRef) -> bool {
    use skrifa::raw::TableProvider;
    use skrifa::raw::tables::head::Flags;

    font.head()
        .is_ok_and(|head| head.flags().contains(Flags::LAST_RESORT_FONT))
}

#[cfg(all(test, feature = "memmap-fonts"))]
mod tests {
    use super::*;

    #[test]
    fn font_files_are_mapped() {
        let font = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../resvg/tests/fonts/NotoSans-Regular.ttf"
        );
        let mut bytes = std::fs::read(font).unwrap();
        let path = std::env::temp_dir().join(format!("usvg-mapped-{}.ttf", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();

        let mut db = Database::new();
        db.load_font_file(&path).unwrap();
        let data = FontdbResolver::new(move || db).load(FontKey(0)).unwrap();

        // A change to the file is only visible if the data is not a copy.
        *bytes.last_mut().unwrap() ^= 1;
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        std::io::Write::write_all(&mut file, &bytes).unwrap();
        let is_mapped = data.as_bytes() == bytes;

        drop((data, file));
        std::fs::remove_file(&path).unwrap();
        assert!(is_mapped);
    }
}
