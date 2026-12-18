use serde::Deserialize;

use super::ResultInfo;
use crate::errors::ApiError;

/// `?page=` and `?per_page=` of a list route.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Paging {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

impl Paging {
    pub const DEFAULT_PER_PAGE: u32 = 100;
    pub const MAX_PER_PAGE: u32 = 1000;

    /// The page and page size asked for, checked.
    pub fn check(&self) -> Result<(u32, u32), ApiError> {
        let page = self.page.unwrap_or(1);
        let per_page = self.per_page.unwrap_or(Self::DEFAULT_PER_PAGE);
        if page == 0 {
            return Err(ApiError::invalid("/page", "page starts at 1"));
        }
        if per_page == 0 || per_page > Self::MAX_PER_PAGE {
            return Err(ApiError::invalid(
                "/per_page",
                format!("per_page must be 1 to {}", Self::MAX_PER_PAGE),
            ));
        }
        Ok((page, per_page))
    }

    /// The items of the page asked for, and the paging facts.
    pub fn slice<T: Clone>(&self, all: &[T]) -> Result<(Vec<T>, ResultInfo), ApiError> {
        let (page, per_page) = self.check()?;
        let start = (page as usize - 1).saturating_mul(per_page as usize);
        let items: Vec<T> = all
            .iter()
            .skip(start)
            .take(per_page as usize)
            .cloned()
            .collect();
        let info = ResultInfo {
            page,
            per_page,
            count: items.len(),
            total_count: all.len(),
            modify_index: None,
        };
        Ok((items, info))
    }
}
