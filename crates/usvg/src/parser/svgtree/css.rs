// Copyright 2026 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
    parse_important,
};

#[derive(Clone, Debug)]
pub(super) struct Declaration<'i> {
    pub(super) name: CowRcStr<'i>,
    pub(super) value: &'i str,
    pub(super) important: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Rule<'i> {
    pub(super) selector: Selector<'i>,
    pub(super) declarations: Vec<Declaration<'i>>,
}

#[derive(Default, Debug)]
pub(super) struct StyleSheet<'i> {
    pub(super) rules: Vec<Rule<'i>>,
}

impl<'i> StyleSheet<'i> {
    pub(super) fn parse_more(&mut self, text: &'i str) {
        let mut input = Parser::new(text);
        for result in StyleSheetParser::new(&mut input, &mut TopLevelRuleParser) {
            match result {
                Ok(rules) => self.rules.extend(rules),
                Err((_, rule, _)) => log::warn!("Skipped an unsupported CSS rule: {}", rule.trim()),
            }
        }

        self.rules.retain(|rule| !rule.declarations.is_empty());
        self.rules
            .sort_by_cached_key(|rule| rule.selector.specificity());
    }
}

pub(super) fn parse_declarations(text: &str) -> Vec<Declaration<'_>> {
    let mut input = Parser::new(text);
    RuleBodyParser::new(&mut input, &mut DeclarationListParser)
        .flatten()
        .collect()
}

struct TopLevelRuleParser;

impl<'i> QualifiedRuleParser<'i> for TopLevelRuleParser {
    type Prelude = Vec<Selector<'i>>;
    type QualifiedRule = Vec<Rule<'i>>;
    type Error = ();

    fn parse_prelude(
        &mut self,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        input.parse_comma_separated(parse_selector)
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<Self::Error>> {
        let declarations: Vec<_> = RuleBodyParser::new(input, &mut DeclarationListParser)
            .flatten()
            .collect();

        Ok(prelude
            .into_iter()
            .map(|selector| Rule {
                selector,
                declarations: declarations.clone(),
            })
            .collect())
    }
}

impl<'i> AtRuleParser<'i> for TopLevelRuleParser {
    type Prelude = ();
    type AtRule = Vec<Rule<'i>>;
    type Error = ();
}

struct DeclarationListParser;

impl<'i> DeclarationParser<'i> for DeclarationListParser {
    type Declaration = Declaration<'i>;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _: &ParserState,
    ) -> Result<Self::Declaration, ParseError<Self::Error>> {
        let start = input.position();
        let mut end = start;
        let mut important = false;

        while !input.is_exhausted() {
            if input.try_parse(parse_important).is_ok() {
                input.expect_exhausted()?;
                important = true;
                break;
            }

            skip_component_value(input)?;
            end = input.position();
        }

        let value = input.slice(start..end);
        if value.is_empty() {
            return Err(ParseError::custom(()));
        }

        Ok(Declaration {
            name,
            value,
            important,
        })
    }
}

impl<'i> AtRuleParser<'i> for DeclarationListParser {
    type Prelude = ();
    type AtRule = Declaration<'i>;
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for DeclarationListParser {
    type Prelude = ();
    type QualifiedRule = Declaration<'i>;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, Declaration<'i>, ()> for DeclarationListParser {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

fn skip_component_value(input: &mut Parser<'_>) -> Result<(), ParseError<()>> {
    let is_block = matches!(
        input.next()?,
        Token::Function(_)
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::CurlyBracketBlock
    );

    if is_block {
        input.parse_nested_block(|input| {
            while input.next().is_ok() {}
            Ok(())
        })?;
    }

    Ok(())
}

#[derive(Clone, Debug)]
enum AttributeOperator<'i> {
    Exists,
    Matches(CowRcStr<'i>),
    Contains(CowRcStr<'i>),
    StartsWith(CowRcStr<'i>),
}

impl AttributeOperator<'_> {
    fn matches(&self, value: &str) -> bool {
        match self {
            AttributeOperator::Exists => true,
            AttributeOperator::Matches(v) => value == &**v,
            AttributeOperator::Contains(v) => value.split(' ').any(|s| s == &**v),
            AttributeOperator::StartsWith(v) => {
                if value == &**v {
                    true
                } else if value.starts_with(&**v) {
                    value.get(v.len()..v.len() + 1) == Some("-")
                } else {
                    false
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
enum PseudoClass {
    FirstChild,
    Link,
    Visited,
    Hover,
    Active,
    Focus,
    Lang,
}

#[derive(Clone, Debug)]
enum SimpleSelectorType<'i> {
    Type(CowRcStr<'i>),
    Universal,
}

#[derive(Clone, Debug)]
enum SubSelector<'i> {
    Attribute(CowRcStr<'i>, AttributeOperator<'i>),
    PseudoClass(PseudoClass),
}

#[derive(Clone, Debug)]
struct SimpleSelector<'i> {
    kind: SimpleSelectorType<'i>,
    subselectors: Vec<SubSelector<'i>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Combinator {
    None,
    Descendant,
    Child,
    AdjacentSibling,
}

#[derive(Clone, Debug)]
struct Component<'i> {
    combinator: Combinator,
    selector: SimpleSelector<'i>,
}

#[derive(Clone, Debug)]
pub(super) struct Selector<'i> {
    components: Vec<Component<'i>>,
}

impl Selector<'_> {
    fn specificity(&self) -> [u8; 3] {
        let mut spec = [0u8; 3];

        for selector in self.components.iter().map(|c| &c.selector) {
            if matches!(selector.kind, SimpleSelectorType::Type(_)) {
                spec[2] = spec[2].saturating_add(1);
            }

            for sub in &selector.subselectors {
                match sub {
                    SubSelector::Attribute(name, _) if &**name == "id" => {
                        spec[0] = spec[0].saturating_add(1)
                    }
                    _ => spec[1] = spec[1].saturating_add(1),
                }
            }
        }

        spec
    }

    pub(super) fn matches(&self, element: roxmltree::Node) -> bool {
        self.matches_impl(self.components.len() - 1, element)
    }

    fn matches_impl(&self, idx: usize, element: roxmltree::Node) -> bool {
        let component = &self.components[idx];

        if !match_selector(&component.selector, element) {
            return false;
        }

        match component.combinator {
            Combinator::Descendant => element
                .ancestors()
                .skip(1)
                .filter(|n| n.is_element())
                .any(|parent| self.matches_impl(idx - 1, parent)),
            Combinator::Child => element
                .parent_element()
                .is_some_and(|parent| self.matches_impl(idx - 1, parent)),
            Combinator::AdjacentSibling => element
                .prev_sibling_element()
                .is_some_and(|prev| self.matches_impl(idx - 1, prev)),
            Combinator::None => true,
        }
    }
}

fn match_selector(selector: &SimpleSelector, element: roxmltree::Node) -> bool {
    if let SimpleSelectorType::Type(name) = &selector.kind
        && element.tag_name().name() != &**name
    {
        return false;
    }

    selector.subselectors.iter().all(|sub| match sub {
        SubSelector::Attribute(name, operator) => element
            .attribute(&**name)
            .is_some_and(|value| operator.matches(value)),
        SubSelector::PseudoClass(class) => match class {
            PseudoClass::FirstChild => element.prev_sibling_element().is_none(),
            // TODO: lang
            // Since we are querying a static SVG we can ignore other pseudo-classes.
            _ => false,
        },
    })
}

fn invalid<T>() -> Result<T, ParseError<()>> {
    Err(ParseError::custom(()))
}

fn parse_selector<'i>(input: &mut Parser<'i>) -> Result<Selector<'i>, ParseError<()>> {
    let mut components: Vec<Component<'i>> = Vec::new();
    let mut combinator = Combinator::None;
    let mut after_whitespace = false;

    while let Ok(token) = input.next_including_whitespace() {
        let token = token.clone();

        match token {
            Token::WhiteSpace(_) => {
                after_whitespace = !components.is_empty();
                continue;
            }
            Token::Delim(c @ ('>' | '+')) if !components.is_empty() => {
                if combinator != Combinator::None {
                    return invalid();
                }

                combinator = if c == '>' {
                    Combinator::Child
                } else {
                    Combinator::AdjacentSibling
                };
                after_whitespace = false;
                continue;
            }
            _ => {}
        }

        if after_whitespace && combinator == Combinator::None {
            combinator = Combinator::Descendant;
        }
        after_whitespace = false;

        let starts_compound = components.is_empty() || combinator != Combinator::None;

        let sub = match token {
            Token::Ident(_) | Token::Delim('*') => {
                if !starts_compound {
                    return invalid();
                }

                let kind = match token {
                    Token::Ident(name) => SimpleSelectorType::Type(name),
                    _ => SimpleSelectorType::Universal,
                };
                components.push(Component {
                    combinator,
                    selector: SimpleSelector {
                        kind,
                        subselectors: Vec::new(),
                    },
                });
                combinator = Combinator::None;
                continue;
            }
            Token::IDHash(id) => {
                SubSelector::Attribute("id".into(), AttributeOperator::Matches(id))
            }
            Token::Delim('.') => match input.next_including_whitespace()? {
                Token::Ident(class) => SubSelector::Attribute(
                    "class".into(),
                    AttributeOperator::Contains(class.clone()),
                ),
                _ => return invalid(),
            },
            Token::SquareBracketBlock => {
                let (name, operator) = input.parse_nested_block(parse_attribute_selector)?;
                SubSelector::Attribute(name, operator)
            }
            Token::Colon => SubSelector::PseudoClass(parse_pseudo_class(input)?),
            _ => return invalid(),
        };

        if starts_compound {
            components.push(Component {
                combinator,
                selector: SimpleSelector {
                    kind: SimpleSelectorType::Universal,
                    subselectors: vec![sub],
                },
            });
            combinator = Combinator::None;
        } else if let Some(last) = components.last_mut() {
            last.selector.subselectors.push(sub);
        }
    }

    if components.is_empty() || combinator != Combinator::None {
        return invalid();
    }

    Ok(Selector { components })
}

fn parse_attribute_selector<'i>(
    input: &mut Parser<'i>,
) -> Result<(CowRcStr<'i>, AttributeOperator<'i>), ParseError<()>> {
    let name = input.expect_ident_cloned()?;

    let operator = match input.next() {
        Err(_) => return Ok((name, AttributeOperator::Exists)),
        Ok(Token::Delim('=')) => AttributeOperator::Matches,
        Ok(Token::IncludeMatch) => AttributeOperator::Contains,
        Ok(Token::DashMatch) => AttributeOperator::StartsWith,
        Ok(_) => return invalid(),
    };
    let value = input.expect_ident_or_string()?.clone();
    input.expect_exhausted()?;

    Ok((name, operator(value)))
}

fn parse_pseudo_class(input: &mut Parser<'_>) -> Result<PseudoClass, ParseError<()>> {
    match input.next_including_whitespace()?.clone() {
        Token::Ident(name) => Ok(cssparser::match_ignore_ascii_case! { &name,
            "first-child" => PseudoClass::FirstChild,
            "link" => PseudoClass::Link,
            "visited" => PseudoClass::Visited,
            "hover" => PseudoClass::Hover,
            "active" => PseudoClass::Active,
            "focus" => PseudoClass::Focus,
            _ => return invalid(),
        }),
        Token::Function(name) if name.eq_ignore_ascii_case("lang") => {
            input.parse_nested_block(|input| {
                input.expect_ident()?;
                Ok(PseudoClass::Lang)
            })
        }
        _ => invalid(),
    }
}
