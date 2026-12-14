//! Pieces every page shares: the message banner, the error mapping for failed saves, and the
//! render helper.

mod banner;
mod confirm;
mod page_renderer;
mod reload;

pub use banner::Banner;
pub use confirm::Confirm;
pub use page_renderer::PageRenderer;
pub use reload::Reload;
