//! im-service 端到端集成测试
//!
//! 覆盖验收用例：TC-IM-01（收发）、TC-IM-02（离线补发）、TC-IM-03（幂等不重）
//! 方式：真实启动 axum 服务（随机端口）+ tokio-tungstenite WS 客户端

use axum::body::Body;
use axum::Router;
use common::config::{ImSettings, JwtConfig};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use im_service::memory::MemoryStore;
use im_service::postgres::PgStore;
use im_service::routes;
use im_service::store::ImStore;
use im_service::AppState;
use protocol::claims::SessionClaims;
use protocol::ws::{WsFrame, WsMessageType};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "test-im-secret";

fn jwt_cfg() -> JwtConfig {
    JwtConfig {
        secret: SECRET.into(),
        ttl_secs: 3600,
        idle_ttl_secs: 1800,
    }
}

fn issue_token(user_id: Uuid, username: &str) -> String {
    let (token, _) = common::jwt::issue(&jwt_cfg(), username, "测试部", &[], user_id).unwrap();
    token
}

fn mem_store() -> Arc<dyn ImStore> {
    Arc::new(MemoryStore::new())
}

fn build_state(store: Arc<dyn ImStore>) -> AppState {
    AppState::new(
        store,
        ImSettings {
            server: Default::default(),
            jwt: jwt_cfg(),
            database: Default::default(),
            admin_url: String::new(),
            internal_token: None,
            notifications: Default::default(),
        },
    )
}

/// 真实监听随机端口，返回地址（供 WS 客户端连接）
async fn spawn_server(state: AppState) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, routes::router(state)).await.unwrap();
    });
    // 等待监听就绪
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    addr
}

/// REST 调用（tower oneshot，与 WS 服务共享同一 state）
async fn rest(
    router: &Router,
    method: axum::http::Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    let mut builder = axum::http::Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status().as_u16();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, value)
}

type WsClient =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// 用 Bearer JWT 换取一次性 WS 票据
async fn fetch_ticket(addr: SocketAddr, token: &str) -> Result<String, ()> {
    let resp = reqwest::Client::new()
        .post(format!("http://{addr}/api/v1/ws-ticket"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| ())?;
    if !resp.status().is_success() {
        return Err(());
    }
    let v: Value = resp.json().await.map_err(|_| ())?;
    v["ticket"].as_str().map(str::to_string).ok_or(())
}

async fn ws_connect(addr: SocketAddr, token: &str) -> WsClient {
    let ticket = fetch_ticket(addr, token).await.expect("换取 WS 票据失败");
    let url = format!("ws://{addr}/ws?ticket={ticket}");
    let (ws, resp) = tokio_tungstenite::connect_async(url).await.unwrap();
    assert_eq!(resp.status(), 101);
    ws
}

async fn ws_send(ws: &mut WsClient, frame: &WsFrame) {
    let text = serde_json::to_string(frame).unwrap();
    ws.send(Message::Text(text.into())).await.unwrap();
}

/// 收取下一帧文本消息并解析
async fn ws_recv(ws: &mut WsClient) -> WsFrame {
    while let Some(msg) = ws.next().await {
        if let Message::Text(t) = msg.unwrap() {
            return serde_json::from_str(&t).unwrap();
        }
    }
    panic!("连接已关闭，未收到帧");
}

/// 内存存储端到端流程（始终运行）
#[tokio::test]
async fn full_message_flow_memory() {
    run_full_flow(build_state(mem_store())).await;
}

/// PostgreSQL 存储端到端流程（门控：EIM_TEST_DATABASE_URL）
#[tokio::test]
async fn full_message_flow_postgres() {
    let Ok(url) = std::env::var("EIM_TEST_DATABASE_URL") else {
        eprintln!("跳过 PG 端到端测试：未设置 EIM_TEST_DATABASE_URL");
        return;
    };
    let store = PgStore::connect(&url, 4).await.unwrap();
    store.reset().await.unwrap();
    run_full_flow(build_state(Arc::new(store))).await;
}

async fn run_full_flow(state: AppState) {
    let rest_router = routes::router(state.clone());
    let addr = spawn_server(state).await;

    let user_a = Uuid::from_u128(101);
    let user_b = Uuid::from_u128(102);
    let token_a = issue_token(user_a, "alice");
    let token_b = issue_token(user_b, "bob");

    // ---- 1. REST 创建单聊会话 ----
    let (status, conv) = rest(
        &rest_router,
        axum::http::Method::POST,
        "/api/v1/conversations/dm",
        Some(&token_a),
        Some(json!({"peer_id": user_b})),
    )
    .await;
    assert_eq!(status, 200);
    let conv_id = Uuid::parse_str(conv["id"].as_str().unwrap()).unwrap();

    // ---- 2. A、B 建立 WS 连接 ----
    let mut ws_a = ws_connect(addr, &token_a).await;
    let mut ws_b = ws_connect(addr, &token_b).await;

    // ---- 3. A 发消息 → B 实时收到，A 收到带 seq 的回显 ----
    let cmid1 = Uuid::new_v4();
    ws_send(
        &mut ws_a,
        &WsFrame::chat(conv_id, cmid1, json!({"text": "你好"})),
    )
    .await;

    let f = ws_recv(&mut ws_b).await;
    assert_eq!(f.msg_type, WsMessageType::Chat);
    assert_eq!(f.conv_seq, Some(1));
    assert_eq!(f.client_msg_id, Some(cmid1));
    assert_eq!(f.payload["text"], "你好");
    assert!(f.msg_id.is_some());

    let fa = ws_recv(&mut ws_a).await;
    assert_eq!(fa.conv_seq, Some(1), "发送者应收到带序号的确认回显");

    // B 标记已读（模拟客户端收到即上报）
    let (status, _) = rest(
        &rest_router,
        axum::http::Method::POST,
        &format!("/api/v1/conversations/{conv_id}/read"),
        Some(&token_b),
        Some(json!({"seq": 1})),
    )
    .await;
    assert_eq!(status, 204);

    // ---- 4. 幂等：相同 client_msg_id 重发 → 不产生新消息（TC-IM-03）----
    ws_send(
        &mut ws_a,
        &WsFrame::chat(conv_id, cmid1, json!({"text": "你好-重试"})),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let (status, hist) = rest(
        &rest_router,
        axum::http::Method::GET,
        &format!("/api/v1/conversations/{conv_id}/messages"),
        Some(&token_b),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        hist["messages"].as_array().unwrap().len(),
        1,
        "重发应被幂等去重"
    );

    // ---- 5. 离线补发（TC-IM-02）----
    drop(ws_b); // B 掉线
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    ws_send(
        &mut ws_a,
        &WsFrame::chat(conv_id, Uuid::new_v4(), json!({"text": "离线消息1"})),
    )
    .await;
    ws_send(
        &mut ws_a,
        &WsFrame::chat(conv_id, Uuid::new_v4(), json!({"text": "离线消息2"})),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let mut ws_b2 = ws_connect(addr, &token_b).await;
    let f1 = ws_recv(&mut ws_b2).await;
    assert_eq!(f1.conv_seq, Some(2));
    assert_eq!(f1.payload["text"], "离线消息1");
    let f2 = ws_recv(&mut ws_b2).await;
    assert_eq!(f2.conv_seq, Some(3));
    assert_eq!(f2.payload["text"], "离线消息2");

    // ---- 6. 已读位点：B 通过 WS read_receipt 上报后重连不再补发 ----
    ws_send(&mut ws_b2, &WsFrame::read_receipt(conv_id, 3)).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    drop(ws_b2);

    let mut ws_b3 = ws_connect(addr, &token_b).await;
    let timeout_result =
        tokio::time::timeout(std::time::Duration::from_millis(400), ws_recv(&mut ws_b3)).await;
    assert!(timeout_result.is_err(), "已读后重连不应再收到补发");

    // ---- 7. 安全：非法/旧式 URL token 拒绝握手；无 token REST 401 ----
    let bad = tokio_tungstenite::connect_async(format!("ws://{addr}/ws?token=invalid-token")).await;
    assert!(bad.is_err(), "非法 token 应拒绝 WS 握手");
    let legacy = tokio_tungstenite::connect_async(format!("ws://{addr}/ws?token={token_b}")).await;
    assert!(legacy.is_err(), "已移除 URL token 兼容，合法 JWT 也应拒绝");

    let (status, body) = rest(
        &rest_router,
        axum::http::Method::GET,
        "/api/v1/conversations",
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);
    assert_eq!(body["code"], 1006);

    // ---- 8. 越权：非会话成员不能读历史 ----
    let user_c = Uuid::from_u128(103);
    let token_c = issue_token(user_c, "carol");
    let (status, body) = rest(
        &rest_router,
        axum::http::Method::GET,
        &format!("/api/v1/conversations/{conv_id}/messages"),
        Some(&token_c),
        None,
    )
    .await;
    assert_eq!(status, 403, "非成员应 403");
    assert_eq!(body["code"], 1007);
}

#[tokio::test]
async fn group_chat_flow_memory() {
    run_group_flow(build_state(mem_store())).await;
}

#[tokio::test]
async fn group_chat_flow_postgres() {
    let Ok(url) = std::env::var("EIM_TEST_DATABASE_URL") else {
        eprintln!("跳过 PG 群聊端到端测试：未设置 EIM_TEST_DATABASE_URL");
        return;
    };
    let store = PgStore::connect(&url, 4).await.unwrap();
    store.reset().await.unwrap();
    run_group_flow(build_state(Arc::new(store))).await;
}

/// 群聊端到端：创建 → 三人在线广播（带 sender_id）→ 新会话通知 → 越权/参数校验
async fn run_group_flow(state: AppState) {
    let rest_router = routes::router(state.clone());
    let addr = spawn_server(state).await;

    let (alice, bob, carol) = (
        Uuid::from_u128(401),
        Uuid::from_u128(402),
        Uuid::from_u128(403),
    );
    let token_a = issue_token(alice, "alice");
    let token_b = issue_token(bob, "bob");
    let token_c = issue_token(carol, "carol");

    // ---- 1. 三人先建立 WS 连接（验证"新会话推送"：建群后在线成员收到 SystemNotice）----
    let mut ws_a = ws_connect(addr, &token_a).await;
    let mut ws_b = ws_connect(addr, &token_b).await;
    let mut ws_c = ws_connect(addr, &token_c).await;

    // ---- 2. alice 建群（bob、carol；重复/含自己项由服务端去重剔除）----
    let (status, conv) = rest(
        &rest_router,
        axum::http::Method::POST,
        "/api/v1/conversations/group",
        Some(&token_a),
        Some(json!({"title": "研发组", "member_ids": [bob, carol, alice, bob]})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(conv["kind"], "group");
    assert_eq!(conv["title"], "研发组");
    assert_eq!(conv["members"].as_array().unwrap().len(), 3);
    let conv_id = Uuid::parse_str(conv["id"].as_str().unwrap()).unwrap();

    // 三名成员都应收到 conversation_created 系统通知
    for ws in [&mut ws_a, &mut ws_b, &mut ws_c] {
        let f = ws_recv(ws).await;
        assert_eq!(
            f.msg_type,
            WsMessageType::SystemNotice,
            "在线成员应收到新会话通知"
        );
        assert_eq!(f.conv_id, Some(conv_id));
        assert_eq!(f.payload["event"], "conversation_created");
        assert_eq!(f.payload["conversation"]["kind"], "group");
    }

    // ---- 3. bob 发言 → 其余两人实时收到，且帧携带 sender_id ----
    let cmid = Uuid::new_v4();
    ws_send(
        &mut ws_b,
        &WsFrame::chat(conv_id, cmid, json!({"text": "大家好"})),
    )
    .await;

    for (ws, expect_sender) in [(&mut ws_a, bob), (&mut ws_c, bob)] {
        let f = ws_recv(ws).await;
        assert_eq!(f.msg_type, WsMessageType::Chat);
        assert_eq!(f.conv_seq, Some(1));
        assert_eq!(f.payload["text"], "大家好");
        assert_eq!(f.sender_id, Some(expect_sender), "下行帧应携带发送者 id");
    }
    // 发送者本人收到回显（client_msg_id 匹配）
    let fa = ws_recv(&mut ws_b).await;
    assert_eq!(fa.client_msg_id, Some(cmid));
    assert_eq!(fa.sender_id, Some(bob));

    // ---- 4. carol 发言 → 历史中两条消息各自带正确的 sender_id ----
    ws_send(
        &mut ws_c,
        &WsFrame::chat(conv_id, Uuid::new_v4(), json!({"text": "收到"})),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let (status, hist) = rest(
        &rest_router,
        axum::http::Method::GET,
        &format!("/api/v1/conversations/{conv_id}/messages"),
        Some(&token_a),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let msgs = hist["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(
        Uuid::parse_str(msgs[0]["sender_id"].as_str().unwrap()).unwrap(),
        bob
    );
    assert_eq!(
        Uuid::parse_str(msgs[1]["sender_id"].as_str().unwrap()).unwrap(),
        carol
    );

    // ---- 5. 越权：非群成员（dave）不能读历史/发言 ----
    let token_d = issue_token(Uuid::from_u128(404), "dave");
    let (status, body) = rest(
        &rest_router,
        axum::http::Method::GET,
        &format!("/api/v1/conversations/{conv_id}/messages"),
        Some(&token_d),
        None,
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], 1007);

    // ---- 6. 参数校验：空标题 / 无其他成员 → 400 ----
    let (status, _) = rest(
        &rest_router,
        axum::http::Method::POST,
        "/api/v1/conversations/group",
        Some(&token_a),
        Some(json!({"title": "   ", "member_ids": [bob]})),
    )
    .await;
    assert_eq!(status, 400, "空标题应 400");

    let (status, _) = rest(
        &rest_router,
        axum::http::Method::POST,
        "/api/v1/conversations/group",
        Some(&token_a),
        Some(json!({"title": "单人团", "member_ids": [alice, alice]})),
    )
    .await;
    assert_eq!(status, 400, "除创建者外无成员应 400");

    // ---- 7. 离线补发：bob 掉线重连只补发位点之后的群消息 ----
    // 先标记已读到 seq=2（前两条 bob 已在线收到）
    let (status, _) = rest(
        &rest_router,
        axum::http::Method::POST,
        &format!("/api/v1/conversations/{conv_id}/read"),
        Some(&token_b),
        Some(json!({"seq": 2})),
    )
    .await;
    assert_eq!(status, 204);

    drop(ws_b);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    ws_send(
        &mut ws_a,
        &WsFrame::chat(conv_id, Uuid::new_v4(), json!({"text": "离线群消息"})),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let mut ws_b2 = ws_connect(addr, &token_b).await;
    let f = ws_recv(&mut ws_b2).await;
    assert_eq!(f.msg_type, WsMessageType::Chat);
    assert_eq!(f.conv_seq, Some(3));
    assert_eq!(f.payload["text"], "离线群消息");
    assert_eq!(f.sender_id, Some(alice));
}

#[tokio::test]
async fn ws_ping_pong() {
    let state = build_state(mem_store());
    let addr = spawn_server(state).await;
    let user = Uuid::from_u128(201);
    let token = issue_token(user, "dave");

    let mut ws = ws_connect(addr, &token).await;
    ws_send(&mut ws, &WsFrame::ping()).await;
    let f = ws_recv(&mut ws).await;
    assert_eq!(f.msg_type, WsMessageType::Pong);
}

#[tokio::test]
async fn rejects_refresh_and_revoked_tokens() {
    let state = build_state(mem_store());
    let router = routes::router(state);
    let uid = Uuid::new_v4();

    let (refresh, _) =
        common::jwt::issue_refresh(&jwt_cfg(), "alice", "测试部", &[], uid, 600).unwrap();
    let (status, _) = rest(
        &router,
        axum::http::Method::GET,
        "/api/v1/conversations",
        Some(&refresh),
        None,
    )
    .await;
    assert_eq!(status, 401, "refresh token 不能作为 Bearer 访问 IM 接口");

    let (access, claims) = common::jwt::issue(&jwt_cfg(), "alice", "测试部", &[], uid).unwrap();
    common::session::revoke_access_jti(Some(uid), &claims.jti, claims.exp).await;
    let (status, _) = rest(
        &router,
        axum::http::Method::GET,
        "/api/v1/conversations",
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, 401, "已吊销的 access token 应立即失效");
}

#[tokio::test]
async fn rest_endpoints_and_errors() {
    let state = build_state(mem_store());
    let router = routes::router(state.clone());
    let addr = spawn_server(state).await;

    let user_a = Uuid::from_u128(301);
    let user_b = Uuid::from_u128(302);
    let token_a = issue_token(user_a, "alice");
    let token_b = issue_token(user_b, "bob");

    // healthz 公开
    let (status, body) = rest(&router, axum::http::Method::GET, "/healthz", None, None).await;
    assert_eq!(status, 200);
    assert_eq!(body["service"], "im-service");

    // 创建会话
    let (_, conv) = rest(
        &router,
        axum::http::Method::POST,
        "/api/v1/conversations/dm",
        Some(&token_a),
        Some(json!({"peer_id": user_b})),
    )
    .await;
    let conv_id = conv["id"].as_str().unwrap().to_string();

    // 会话列表
    let (status, list) = rest(
        &router,
        axum::http::Method::GET,
        "/api/v1/conversations",
        Some(&token_a),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(list.as_array().unwrap().len(), 1);

    // REST 发消息 → 200，且 WS 在线对端实时收到
    let mut ws_b = ws_connect(addr, &token_b).await;
    let (status, msg) = rest(
        &router,
        axum::http::Method::POST,
        &format!("/api/v1/conversations/{conv_id}/messages"),
        Some(&token_a),
        Some(json!({"client_msg_id": Uuid::new_v4(), "payload": {"text": "REST 消息"}})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(msg["seq"], 1);
    let f = ws_recv(&mut ws_b).await;
    assert_eq!(f.payload["text"], "REST 消息");
    assert_eq!(f.conv_seq, Some(1));

    // 不存在的会话 → 404
    let ghost = Uuid::new_v4();
    let (status, body) = rest(
        &router,
        axum::http::Method::GET,
        &format!("/api/v1/conversations/{ghost}/messages"),
        Some(&token_a),
        None,
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["code"], 2001);

    let (status, _body) = rest(
        &router,
        axum::http::Method::POST,
        &format!("/api/v1/conversations/{ghost}/read"),
        Some(&token_a),
        Some(json!({"seq": 1})),
    )
    .await;
    assert_eq!(status, 404);

    // 非法 WS 帧（缺少 client_msg_id）→ 收到 Error 帧
    let mut ws_a = ws_connect(addr, &token_a).await;
    // 先排空连接时的离线补发（A 有 1 条未读）
    let catchup = ws_recv(&mut ws_a).await;
    assert_eq!(catchup.msg_type, WsMessageType::Chat);
    assert_eq!(catchup.conv_seq, Some(1));

    let bad_frame = json!({
        "msg_type": "chat",
        "conv_id": conv_id,
        "payload": {"text": "x"},
        "ts": 0,
    });
    ws_a.send(Message::Text(bad_frame.to_string().into()))
        .await
        .unwrap();
    let f = ws_recv(&mut ws_a).await;
    assert_eq!(f.msg_type, WsMessageType::Error);
}

#[tokio::test]
async fn claims_user_id_validation() {
    // user_id 非法的 token 不应建立连接（防御性）
    let state = build_state(mem_store());
    let addr = spawn_server(state).await;
    // 手工构造 sub 非法的 token
    let claims = SessionClaims {
        sub: "not-a-uuid".into(),
        username: "evil".into(),
        dept: "-".into(),
        roles: vec![],
        iat: 0,
        exp: chrono::Utc::now().timestamp() + 3600,
        jti: Uuid::new_v4(),
        device: String::new(),
        token_type: "access".into(),
        iss: None,
        aud: None,
    };
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap();
    // 换票可能直接 401；若换到票据，握手成功后连接也应立即被关闭
    if let Ok(ticket) = fetch_ticket(addr, &token).await {
        let result =
            tokio_tungstenite::connect_async(format!("ws://{addr}/ws?ticket={ticket}")).await;
        if let Ok((mut ws, _)) = result {
            let msg = tokio::time::timeout(std::time::Duration::from_millis(500), ws.next()).await;
            match msg {
                Ok(Some(Err(_))) | Ok(None) | Err(_) => {} // 连接关闭/超时均符合预期
                Ok(Some(Ok(Message::Text(_)))) => panic!("非法 user_id 不应收到任何帧"),
                Ok(Some(Ok(_))) => {}
            }
        }
    }
}

/// 两个独立的消息总线模拟跨节点通知完全中断。客户端只能从摘要发现尾部缺口。
#[tokio::test]
#[ignore = "requires isolated EIM_TEST_DATABASE_URL"]
async fn two_nodes_reconcile_missing_tail_postgres() {
    let url = std::env::var("EIM_TEST_DATABASE_URL").expect("isolated database required");
    let a = build_state(Arc::new(PgStore::connect(&url, 3).await.unwrap()));
    let b = build_state(Arc::new(PgStore::connect(&url, 3).await.unwrap()));
    let alice = Uuid::new_v4();
    let bob = Uuid::new_v4();
    let token = issue_token(bob, "bob");
    let id = a.store.open_dm(alice, bob).await.unwrap().id;
    let router = routes::router(b.clone());
    let mut receiver = ws_connect(spawn_server(b).await, &token).await;
    let mut sender = ws_connect(spawn_server(a).await, &issue_token(alice, "alice")).await;
    let cmid = Uuid::new_v4();
    let msg = WsFrame::chat(id, cmid, json!({"text":"only frame"}));
    ws_send(&mut sender, &msg).await;
    let ack = tokio::time::timeout(std::time::Duration::from_secs(4), ws_recv(&mut sender))
        .await
        .unwrap();
    assert_eq!(ack.client_msg_id, Some(cmid));
    assert!(tokio::time::timeout(
        std::time::Duration::from_millis(150),
        ws_recv(&mut receiver)
    )
    .await
    .is_err());
    let (status, convs) = rest(
        &router,
        axum::http::Method::GET,
        "/api/v1/conversations",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(convs[0]["last_seq"], 1);
    assert_eq!(convs[0]["unread"], 1);
    let history = format!("/api/v1/conversations/{id}/messages?after_seq=0&limit=200");
    let (status, page) = rest(
        &router,
        axum::http::Method::GET,
        &history,
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        page["messages"][0]["msg_id"],
        ack.msg_id.unwrap().to_string()
    );
    // 在发布前中断：直接落库、丢弃写节点，再从新连接重试相同客户端 ID。
    let writer = PgStore::connect(&url, 2).await.unwrap();
    let second = Uuid::new_v4();
    let saved = writer
        .append(id, alice, second, json!({"text":"persisted"}))
        .await
        .unwrap();
    drop(writer);
    let reopened = PgStore::connect(&url, 2).await.unwrap();
    assert_eq!(
        reopened
            .append(id, alice, second, json!({}))
            .await
            .unwrap()
            .msg_id,
        saved.msg_id
    );
    let (status, page) = rest(
        &router,
        axum::http::Method::GET,
        &history,
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(page["messages"].as_array().unwrap().len(), 2);
    assert_eq!(page["messages"][1]["msg_id"], saved.msg_id.to_string());
}
