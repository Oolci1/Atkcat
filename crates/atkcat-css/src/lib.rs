//! CSS3 parser, specificity cascade, `@media` queries, `var()`/`calc()`, and style resolution.

pub mod cascade;
pub mod parser;

pub use cascade::{
    compute_styles, AlignItems, BoxSizing, Color, ComputedStyle, Display, EdgeSizes,
    FlexDirection, FlexWrap, JustifyContent, Length, Overflow, Position, StyleTree, TextAlign,
    ViewportSize,
};
pub use parser::{
    parse_stylesheet, Declaration, MediaRule, Rule, Selector, Specificity, Stylesheet,
};
