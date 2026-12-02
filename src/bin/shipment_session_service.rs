use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
use serde::Serialize;
use shipment_video_handoff::{
    infrai_client::{InfraiClient, InfraiError},
    shipment_session::{plan_session, PolicyError, SessionHandoff, SessionRequest},
};
use std::{env, sync::Arc};

#[derive(Clone)]
struct AppState {
    infrai: InfraiClient,
    bucket: String,
}

#[derive(Debug, thiserror::Error)]
enum ServiceError {
    #[error(transparent)]
    Policy(#[from] PolicyError),
    #[error(transparent)]
    Infrai(#[from] InfraiError),
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

impl axum::response::IntoResponse for ServiceError {
    fn into_response(self) -> axum::response::Response {
        let status = match &self {
            ServiceError::Policy(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ServiceError::Infrai(InfraiError::Rejected { status, .. })
                if (400..500).contains(status) =>
            {
                StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_REQUEST)
            }
            ServiceError::Infrai(_) => StatusCode::BAD_GATEWAY,
        };
        (
            status,
            Json(ErrorResponse {
                error: self.to_string(),
            }),
        )
            .into_response()
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let api_key = env::var("INFRAI_API_KEY")?;
    let base_url = env::var("INFRAI_BASE_URL").unwrap_or_else(|_| "https://api.infrai.cc".into());
    let bucket =
        env::var("SHIPMENT_ARCHIVE_BUCKET").unwrap_or_else(|_| "shipment-session-artefacts".into());
    let infrai = InfraiClient::new(api_key, &base_url)?;
    infrai.create_bucket(&bucket).await?;

    let state = Arc::new(AppState { infrai, bucket });
    let app = Router::new()
        .route("/shipment-sessions", post(open_session))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
    println!("shipment session service listening on http://127.0.0.1:8080");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn open_session(
    State(state): State<Arc<AppState>>,
    Json(input): Json<SessionRequest>,
) -> Result<(StatusCode, Json<SessionHandoff>), ServiceError> {
    let plan = plan_session(&input)?;
    state.infrai.create_room(&plan.room).await?;
    let participant_token = state
        .infrai
        .issue_room_token(
            &plan.room,
            &input.driver_id,
            &input.driver_name,
            plan.token_ttl_s,
        )
        .await?;
    let recording_upload_url = state
        .infrai
        .presign_recording(
            &state.bucket,
            &plan.object_key,
            &input.content_type,
            plan.max_bytes,
            plan.upload_ttl_s,
            &plan.idempotency_key,
        )
        .await?;

    Ok((
        StatusCode::CREATED,
        Json(SessionHandoff {
            room: plan.room,
            participant_token,
            archive_bucket: state.bucket.clone(),
            archive_object_key: plan.object_key,
            recording_upload_url,
            recording_content_type: input.content_type,
            recording_max_bytes: plan.max_bytes,
        }),
    ))
}
