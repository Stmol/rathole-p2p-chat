//! Shared component-level contracts.
//!
//! Concrete renderers live under [`super::components`]. Their inputs are typed
//! props plus config and theme values, which keeps presentation code independent
//! from the [`super::app::TuiApp`] orchestrator that owns mutable state.

/// Marker implemented by internal TUI components.
///
/// Concrete components intentionally expose typed props and updates instead of
/// forcing unrelated data through one generic render context.
#[allow(dead_code)]
pub(crate) trait Component {
    /// Clears the component's temporary local state.
    fn reset(&mut self);
}