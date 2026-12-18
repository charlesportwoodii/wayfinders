use wayfinder::http::api::Paging;

#[test]
fn per_page_over_1000_is_rejected() {
    let p = Paging {
        page: Some(1),
        per_page: Some(1001),
    };
    let err = p.check().unwrap_err();
    assert_eq!(err.code(), 1001);
    assert_eq!(err.status().as_u16(), 422);
}

#[test]
fn page_zero_is_rejected() {
    let p = Paging {
        page: Some(0),
        per_page: None,
    };
    assert_eq!(p.check().unwrap_err().code(), 1001);
}

#[test]
fn paging_slices_and_counts() {
    let all: Vec<u32> = (0..250).collect();
    let (items, info) = Paging {
        page: Some(3),
        per_page: None,
    }
    .slice(&all)
    .unwrap();
    assert_eq!(items, (200..250).collect::<Vec<_>>());
    assert_eq!(
        (info.page, info.per_page, info.count, info.total_count),
        (3, 100, 50, 250)
    );
}
