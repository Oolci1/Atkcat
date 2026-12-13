//! CSS3/4 parser, specificity cascade, `@media` queries, `var()`/`calc()`, Flexbox/Grid/Visual properties.

pub mod cascade;
pub mod parser;

pub use cascade::{
    compute_styles, compute_styles_with_scheme, AlignContent, AlignItems, BoxShadow, BoxSizing,
    Color, ColorScheme, ComputedStyle, Display, EdgeSizes, FlexDirection, FlexWrap, Float,
    Gradient, GradientStop, GridTrack, JustifyContent, Length, Overflow, Position, StyleTree,
    TextAlign, ViewportSize,
};
pub use parser::{
    parse_declarations, parse_stylesheet, AttrOp, AttrSelector, Declaration, MediaRule, Rule,
    Selector, SimpleSelector, Specificity, Stylesheet,
};
