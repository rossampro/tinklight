pub mod connections;
pub mod ensure;
pub mod gpt_live;
pub mod http;
pub mod remote_auth;
pub mod ssh_tunnel;
pub mod tickets;
pub mod win32_pipe;
pub mod ws;

pub use connections::{ConnectionKind, ConnectionRegistry, SavedConnection};
pub use ensure::{
    EnsureError, assert_local_gateway_endpoint, ensure_local_gateway, find_hermes_binary,
    parse_gateway_ensure_output,
};
pub use gpt_live::{
    GptLiveCommand, GptLiveEvent, GptLiveHandle, LiveWireProtocol, chunk_utf8, decode_server_event,
    encode_client_event, parse_wire_protocol,
};
pub use http::{GatewayHttpClient, GatewayHttpError, encode_uri_component};
pub use remote_auth::{
    RemoteAuthStatus, build_native_authorize_url, build_ws_url_with_query_param,
    fetch_cloud_machines, generate_pkce_pair, inspect_connection_auth_status,
    inspect_connection_auth_status_at, remote_api_origin, resolve_remote_http_headers,
    resolve_remote_ws_url, sign_in_remote_gateway, sign_out_remote_gateway,
    sign_out_remote_gateway_at, start_cloud_machine, test_connection, token_needs_refresh,
};
pub use ssh_tunnel::{
    SshGatewaySession, SshTicketClient, SshTunnelGuard, build_ssh_args, build_ssh_exec_args,
    build_ssh_forward_args, extract_loopback_port, parse_ticket_reply, parse_tickets_hello,
};
pub use tickets::{
    Ticket, TicketBridge, TicketError, TicketPurpose, native_grant_purpose, routed_endpoint,
};
pub use win32_pipe::windows_pipe_name;
pub use ws::{
    ConnectionState, GatewayWsClient, GatewayWsError, InboundServerRequest, ServerRequestHandle,
};

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use hermes_protocol::{GatewayEndpoint, ServerRequestKind};
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    fn sample_endpoint() -> GatewayEndpoint {
        GatewayEndpoint {
            profile_id: r"C:\Users\Alice\.hermes".to_string(),
            instance_id: "inst-1".to_string(),
            authority_epoch: 1,
            runtime_protocol: 1,
            api_origin: "http://127.0.0.1:41001".to_string(),
            capabilities: vec!["session-authority-v1".to_string()],
            supervisor: "manual".to_string(),
            control_home: None,
            code_sha: Some("abc".to_string()),
            transport: None,
        }
    }

    #[test]
    fn ensure_output_validation() {
        let ep = sample_endpoint();
        let raw = serde_json::to_string(&json!({
            "state": "ready",
            "endpoint": ep,
            "client_code_sha": "abc",
        }))
        .unwrap();
        let (parsed, warn) = parse_gateway_ensure_output(0, &raw, "").unwrap();
        assert_eq!(parsed.instance_id, "inst-1");
        assert!(warn.is_none());

        // Rejects non-loopback endpoint.
        let mut bad = ep.clone();
        bad.api_origin = "http://example.com:8080".to_string();
        assert!(assert_local_gateway_endpoint(&bad).is_err());

        // Accepts restart_wait draining endpoint.
        let drain = serde_json::to_string(&json!({
            "state": "draining",
            "reason_code": "restart_wait",
            "endpoint": ep,
        }))
        .unwrap();
        assert!(parse_gateway_ensure_output(0, &drain, "").is_ok());
    }

    #[test]
    fn ticket_debug_is_redacted_and_purposes_match() {
        let t = Ticket::new("super-secret-ticket".to_string());
        assert!(!format!("{t:?}").contains("super-secret-ticket"));
        assert_eq!(
            native_grant_purpose("/api/profiles", "POST"),
            TicketPurpose::NativeProfileCreate
        );
        assert_eq!(
            native_grant_purpose("/api/profiles/work", "DELETE"),
            TicketPurpose::NativeProfileRegistry
        );
        assert_eq!(
            native_grant_purpose("/api/profiles/sessions", "DELETE"),
            TicketPurpose::NativeHttp
        );
    }

    #[test]
    fn routed_endpoint_maps_sibling_profile() {
        let ep = sample_endpoint();
        let work = routed_endpoint(&ep, "work").unwrap();
        assert!(work.profile_id.ends_with(r"profiles\work") || work.profile_id.ends_with("profiles/work"));
        assert_eq!(work.control_home.as_deref(), Some(ep.profile_id.as_str()));
        assert!(routed_endpoint(&ep, "../evil").is_err());
    }

    #[tokio::test]
    async fn mock_ws_verifies_subprotocol_no_origin_caps_rpc_srq_and_reconnect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (hdr_tx, mut hdr_rx) = mpsc::unbounded_channel::<(Option<String>, Option<String>)>();
        let (caps_tx, mut caps_rx) = mpsc::unbounded_channel::<serde_json::Value>();
        let (srq_ans_tx, mut srq_ans_rx) = mpsc::unbounded_channel::<serde_json::Value>();

        tokio::spawn(async move {
            for conn_idx in 0..2 {
                let (tcp, _) = listener.accept().await.unwrap();
                let hdr_tx = hdr_tx.clone();
                let ws = tokio_tungstenite::accept_hdr_async(tcp, |req: &Request, mut resp: Response| {
                    let proto = req
                        .headers()
                        .get("Sec-WebSocket-Protocol")
                        .and_then(|v| v.to_str().ok())
                        .map(ToString::to_string);
                    let origin = req
                        .headers()
                        .get("Origin")
                        .and_then(|v| v.to_str().ok())
                        .map(ToString::to_string);
                    let _ = hdr_tx.send((proto, origin));
                    resp.headers_mut().insert(
                        "Sec-WebSocket-Protocol",
                        "hermes-gateway-v1".parse().unwrap(),
                    );
                    Ok(resp)
                })
                .await
                .unwrap();

                let (mut sink, mut stream) = ws.split();
                // Emit gateway.ready
                let ready = json!({
                    "jsonrpc": "2.0",
                    "method": "event",
                    "params": { "type": "gateway.ready", "payload": { "replay_epoch": "e1" } }
                });
                sink.send(Message::Text(ready.to_string().into())).await.unwrap();

                // On first connection, send an approval server->client request.
                if conn_idx == 0 {
                    let srq = json!({
                        "jsonrpc": "2.0",
                        "id": "srq-1",
                        "method": "approval",
                        "params": { "session_id": "s1", "command": "echo hi" }
                    });
                    sink.send(Message::Text(srq.to_string().into())).await.unwrap();
                }

                while let Some(Ok(Message::Text(txt))) = stream.next().await {
                    let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
                    if v.get("method").and_then(|m| m.as_str()) == Some("client.capabilities") {
                        let _ = caps_tx.send(v["params"].clone());
                        let reply = json!({"jsonrpc":"2.0","id":v["id"],"result":{"server_requests":true}});
                        sink.send(Message::Text(reply.to_string().into())).await.unwrap();
                    } else if v.get("method").and_then(|m| m.as_str()) == Some("session.list") {
                        let reply = json!({"jsonrpc":"2.0","id":v["id"],"result":{"sessions":[{"id":"s1","title":"Demo"}]}});
                        sink.send(Message::Text(reply.to_string().into())).await.unwrap();
                    } else if v.get("id").and_then(|i| i.as_str()) == Some("srq-1") {
                        let _ = srq_ans_tx.send(v["result"].clone());
                        if conn_idx == 0 {
                            break;
                        }
                    }
                }
            }
        });

        let (client, mut _events, _states) = GatewayWsClient::new(true);
        let (srq_tx, mut srq_rx) = mpsc::unbounded_channel();
        client.set_server_request_sender(srq_tx).await;

        let url = format!("ws://{addr}/api/ws?ticket=should-be-stripped");
        client.connect_once(&url, Some(&Ticket::new("t1".into())), None).await.unwrap();

        let (proto1, origin1) = hdr_rx.recv().await.unwrap();
        assert_eq!(proto1.as_deref(), Some("hermes-gateway-v1, hermes-gateway-ticket.t1"));
        assert!(origin1.is_none());

        let caps = caps_rx.recv().await.unwrap();
        assert_eq!(caps["server_requests"], true);
        assert_eq!(caps["desktop_local"], true);

        let list: hermes_protocol::SessionListResult = client
            .call("session.list", &hermes_protocol::SessionListParams::default())
            .await
            .unwrap();
        assert_eq!(list.sessions.len(), 1);
        assert_eq!(list.sessions[0].display_title(), "Demo");

        let srq = srq_rx.recv().await.unwrap();
        assert!(matches!(srq.kind, ServerRequestKind::Approval(_)));
        assert!(srq.handle.respond(json!({"choice": "once"})));
        // Idempotent second respond returns false.
        assert!(!srq.handle.respond(json!({"choice": "deny"})));
        let ans = srq_ans_rx.recv().await.unwrap();
        assert_eq!(ans["choice"], "once");

        // Reconnect uses a fresh ticket t2.
        client.close().await;
        client.connect_once(&url, Some(&Ticket::new("t2".into())), None).await.unwrap();
        let (proto2, origin2) = hdr_rx.recv().await.unwrap();
        assert_eq!(proto2.as_deref(), Some("hermes-gateway-v1, hermes-gateway-ticket.t2"));
        assert!(origin2.is_none());
    }
}
