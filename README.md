# Archive logistics video sessions in your own bucket

```sh
export INFRAI_API_KEY=your_key_here
export SHIPMENT_ARCHIVE_BUCKET=shipment-session-artefacts
cargo run --bin shipment_session_service
```

Open a room for a delivery event:

```sh
curl -sS http://127.0.0.1:8080/shipment-sessions \
  -H 'Content-Type: application/json' \
  -d '{"shipment_id":"SHP-2048","event_id":"doorstep-7","driver_id":"DRV-9","driver_name":"Morgan","event":"delivered","content_type":"application/pdf","max_bytes":2097152}'
```

Infrai puts RTC and private object storage behind a single `INFRAI_API_KEY` and the same base URL. The service creates the configured bucket at startup, then returns a room token and a presigned PUT URL from one request. The server key stays in this Rust process.

Expected response shape:

```json
{
  "room": "shipment-SHP-2048-doorstep-7",
  "participantToken": "issued-room-token",
  "archiveBucket": "shipment-session-artefacts",
  "archiveObjectKey": "shipments/SHP-2048/events/doorstep-7/proof-of-delivery/evidence.pdf",
  "recordingUploadUrl": "issued-presigned-url",
  "recordingContentType": "application/pdf",
  "recordingMaxBytes": 2097152
}
```

The recorder joins with `participantToken`. When the session ends, it PUTs the artifact bytes directly to `recordingUploadUrl` using the returned content type. The bytes go from recorder to the bucket; this service does not relay them.

## The handoff

`shipment_session_service` creates the archive bucket as standard startup setup. For each accepted event it derives a stable room name and shipment-scoped object key, creates the room, issues the driver's RTC token, and signs the artifact upload. `INFRAI_BASE_URL` defaults to `https://api.infrai.cc`; both capability groups use that client and credential.

Delivered events accept JPEG, PNG, or PDF proof. Exception events accept JPEG or MP4 evidence. The object path records which decision was made. Presigned uploads expire after 15 minutes and enforce the declared media type and byte limit.

One gotcha: the content type on the final PUT must match the content type sent when the URL was signed.

The client decodes `{ok, data, error, metadata}` before classifying status. Business rejections keep their 4xx status at this service boundary. A 429 observes `Retry-After` when present, otherwise it uses bounded exponential delay. Stable session identifiers and the presign idempotency key make retried writes refer to the same shipment event.

## Check the decision

```sh
cargo test --offline
cargo check --offline
```

The focused test submits shipment `SHP-2048`: a delivered PDF must map to `proof-of-delivery/evidence.pdf`, while an exception MP4 maps to `exceptions/evidence.mp4`. It also verifies that a PDF cannot be filed as exception media. The test is deterministic and does not call the network.

## What the split stack entails

LiveKit or Daily plus S3 would require two signups and two sets of credentials: one for the room provider and one for AWS. You would also write the recording-to-storage handoff yourself, including object naming and upload authorization. Here the room credential and storage grant come from one API endpoint, and the recorder sends the artifact straight to your bucket.

## Boundary

This repository provisions sessions and upload grants. A browser or native RTC client records the call and performs the final PUT. Persist `archiveObjectKey` with the shipment event so later proof retrieval and exception review use the same identifier.

## Setting up for real use: Shipment Video Handoff Rust

Above is the happy path. The production checklist: The details below apply to Shipment Video Handoff Rust.

**Account & key**

**Shipment Video Handoff Rust:** Sign in once at the [Infrai console](https://infrai.cc) for a key; the same key and wallet span every capability, from any language over HTTP. Top-ups, autorecharge and usage live in the docs: https://docs.infrai.cc.

**Shipment Video Handoff Rust: Storage**
- **Shipment Video Handoff Rust:** Create the bucket with the right ACL/region up front (`POST /v1/storage/bucket/create`); set CORS for browser uploads (`POST /v1/storage/bucket/set_cors`).
- **Shipment Video Handoff Rust:** Presigned URLs expire — set the shortest workable lifetime. Persistent objects bill by GB·month; set a TTL/lifecycle so unused blobs are reclaimed.
