use std::sync::atomic::{AtomicUsize, Ordering};

use wayfinder::errors::ApiError;
use wayfinder::http::api::batch::SaveLoop;

#[tokio::test]
async fn conflict_retries_three_times_then_409() {
    let calls = AtomicUsize::new(0);
    let err = SaveLoop::run(None, || async {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<Option<()>, ApiError>(None)
    })
    .await
    .unwrap_err();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(err.status().as_u16(), 409);
    assert_eq!(err.code(), 1003);
}

#[tokio::test]
async fn second_try_wins() {
    let calls = AtomicUsize::new(0);
    let out = SaveLoop::run(None, || async {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, ApiError>((n == 1).then_some(n))
    })
    .await
    .unwrap();
    assert_eq!(out, 1);
}

#[tokio::test]
async fn if_match_mismatch_is_412_without_retry() {
    let calls = AtomicUsize::new(0);
    let err = SaveLoop::run(Some(7), || async {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<Option<()>, ApiError>(None)
    })
    .await
    .unwrap_err();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(err.status().as_u16(), 412);
    assert_eq!(err.code(), 1005);
}

#[tokio::test]
async fn attempt_error_stops_at_once() {
    let calls = AtomicUsize::new(0);
    let err = SaveLoop::run(None, || async {
        calls.fetch_add(1, Ordering::SeqCst);
        Err::<Option<()>, _>(ApiError::Unavailable)
    })
    .await
    .unwrap_err();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(err.code(), 1006);
}
