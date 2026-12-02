use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShipmentEvent {
    Delivered,
    Exception,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SessionRequest {
    pub shipment_id: String,
    pub event_id: String,
    pub driver_id: String,
    pub driver_name: String,
    pub event: ShipmentEvent,
    pub content_type: String,
    pub max_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionPlan {
    pub room: String,
    pub object_key: String,
    pub max_bytes: u64,
    pub token_ttl_s: u32,
    pub upload_ttl_s: u32,
    pub idempotency_key: String,
}

#[derive(Debug, Error)]
pub enum PolicyError {
    #[error("shipment, event, and driver identifiers must contain only letters, digits, dash, or underscore")]
    InvalidIdentifier,
    #[error("delivered events accept image/jpeg, image/png, or application/pdf")]
    InvalidDeliveryMedia,
    #[error("exception events accept image/jpeg or video/mp4")]
    InvalidExceptionMedia,
    #[error("max_bytes must be between 1 and the event limit")]
    InvalidSize,
}

pub fn plan_session(input: &SessionRequest) -> Result<SessionPlan, PolicyError> {
    for value in [&input.shipment_id, &input.event_id, &input.driver_id] {
        if value.is_empty()
            || value.len() > 64
            || !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return Err(PolicyError::InvalidIdentifier);
        }
    }

    let (folder, extension, limit) = match input.event {
        ShipmentEvent::Delivered => {
            let extension = match input.content_type.as_str() {
                "image/jpeg" => "jpg",
                "image/png" => "png",
                "application/pdf" => "pdf",
                _ => return Err(PolicyError::InvalidDeliveryMedia),
            };
            ("proof-of-delivery", extension, 12 * 1024 * 1024)
        }
        ShipmentEvent::Exception => {
            let extension = match input.content_type.as_str() {
                "image/jpeg" => "jpg",
                "video/mp4" => "mp4",
                _ => return Err(PolicyError::InvalidExceptionMedia),
            };
            ("exceptions", extension, 80 * 1024 * 1024)
        }
    };
    if input.max_bytes == 0 || input.max_bytes > limit {
        return Err(PolicyError::InvalidSize);
    }

    let room = format!("shipment-{}-{}", input.shipment_id, input.event_id);
    let object_key = format!(
        "shipments/{}/events/{}/{}/evidence.{}",
        input.shipment_id, input.event_id, folder, extension
    );
    Ok(SessionPlan {
        idempotency_key: format!("{}-{}-artifact", input.shipment_id, input.event_id),
        room,
        object_key,
        max_bytes: input.max_bytes,
        token_ttl_s: 3_600,
        upload_ttl_s: 900,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHandoff {
    pub room: String,
    pub participant_token: String,
    pub archive_bucket: String,
    pub archive_object_key: String,
    pub recording_upload_url: String,
    pub recording_content_type: String,
    pub recording_max_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(event: ShipmentEvent, content_type: &str, max_bytes: u64) -> SessionRequest {
        SessionRequest {
            shipment_id: "SHP-2048".into(),
            event_id: "doorstep-7".into(),
            driver_id: "DRV-9".into(),
            driver_name: "Morgan".into(),
            event,
            content_type: content_type.into(),
            max_bytes,
        }
    }

    #[test]
    fn routes_delivery_and_exception_artifacts_by_business_event() {
        let delivered = plan_session(&request(
            ShipmentEvent::Delivered,
            "application/pdf",
            2 * 1024 * 1024,
        ))
        .unwrap();
        assert_eq!(
            delivered.object_key,
            "shipments/SHP-2048/events/doorstep-7/proof-of-delivery/evidence.pdf"
        );
        assert_eq!(delivered.room, "shipment-SHP-2048-doorstep-7");

        let exception = plan_session(&request(
            ShipmentEvent::Exception,
            "video/mp4",
            20 * 1024 * 1024,
        ))
        .unwrap();
        assert!(exception.object_key.ends_with("/exceptions/evidence.mp4"));
        assert!(plan_session(&request(ShipmentEvent::Exception, "application/pdf", 1024)).is_err());
    }
}
