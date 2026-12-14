// style-fixture-path: src/http/ui/zones/routes.rs
use axum::extract::State;

// Lists the zones
pub async fn list(State(page): State<ZonesPage>) -> Response {
    let view = page.service().list();
    Response::html(view)
}

// Saves one record
pub async fn save(State(page): State<ZonesPage>, form: Form<RecordForm>) -> Response {
    match page.service().save_record(form.0).await {
        Ok(outcome) => Response::redirect(outcome.location()),
        Err(error) => Response::banner(error),
    }
}
