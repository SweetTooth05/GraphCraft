//! GraphCraft core: model, query engine, scene layout, audit and export.
//!
//! The crate is UI independent on purpose. The GPUI app paints `Scene`s, the
//! MCP server serialises the same `DataView`s and PNG renders, and the tests
//! exercise both without a window.

pub mod agent;
pub mod audit;
pub mod dashboard;
pub mod dataset;
pub mod dax;
pub mod dax_eval;
pub mod engine;
pub mod layout;
pub mod model;
pub mod query;
pub mod raster;
pub mod scale;
pub mod scene;
pub mod suggest;
pub mod theme;
pub mod tools;
pub mod transform;
pub mod value;
pub mod visual;
pub mod workspace;

pub use dashboard::Dashboard;
pub use dataset::{Dataset, FieldRef};
pub use query::DataView;
pub use scene::Scene;
pub use theme::Theme;
pub use visual::{Visual, VisualKind};
pub use workspace::Workspace;
