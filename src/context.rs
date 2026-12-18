use std::sync::Arc;

use crate::state::AppState;
use crate::web::StaticSite;

#[derive(Clone)]
pub struct AppContext {
    pub state: Arc<AppState>,
    pub static_site: Option<Arc<StaticSite>>,
}
