//! 路由级集成测试（tower oneshot + 内存存储）
//!
//! 覆盖：鉴权、创建/列表/过滤、完成/重开、权限（负责人/创建者/无关人）、
//! 参数校验、删除。

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use common::config::TaskSettings;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use task_service::memory::MemoryStore;
use task_service::routes;
use task_service::AppState;
use tower::ServiceExt;
use uuid::Uuid;

thread_local! {
    /// 每个测试线程独立存储（测试并行隔离；同线程内多次 call 共享状态）
    static STORE: Arc<MemoryStore> = Arc::new(MemoryStore::new());
}

fn app() -> axum::Router {
    let state = AppState {
        store: STORE.with(|v| v.clone()),
        settings: Arc::new(TaskSettings::default()),
    };
    routes::router(state)
}

fn token_for(user: Uuid, username: &str) -> String {
    common::jwt::issue(&TaskSettings::default().jwt, username, "测试部", &[], user)
        .map(|(t, _)| t)
        .unwrap()
}

async fn call(
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: impl Into<Option<Value>>,
) -> (StatusCode, Value) {
    let body: Option<Value> = body.into();
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let has_body = body.is_some();
    let payload = body
        .map(|b| Body::from(serde_json::to_vec(&b).unwrap()))
        .unwrap_or_else(|| Body::empty());
    if has_body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let resp = app().oneshot(builder.body(payload).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

#[tokio::test]
async fn unauthenticated_rejected() {
    let (status, body) = call("GET", "/api/v1/tasks", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], 1006);
}

#[tokio::test]
async fn health_public() {
    let (status, body) = call("GET", "/healthz", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["service"], "task-service");
}

#[tokio::test]
async fn create_and_list_flow() {
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let c = Uuid::new_v4();
    let ta = token_for(a, "alice");

    // A 创建并指派给 B
    let (status, created) = call(
        "POST",
        "/api/v1/tasks",
        Some(&ta),
        json!({
            "title": "  准备周会材料  ",
            "description": "投影 + 会议室",
            "priority": "high",
            "assignee_id": b,
            "due_at": 1893456000000i64,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["title"], "准备周会材料"); // trim
    assert_eq!(created["priority"], "high");
    assert_eq!(created["assignee_id"], b.to_string());
    assert_eq!(created["creator_id"], a.to_string());
    let task_id = created["id"].as_str().unwrap().to_string();

    // B（负责人）默认 scope=assigned 可见
    let tb = token_for(b, "bob");
    let (status, list) = call("GET", "/api/v1/tasks", Some(&tb), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["total"], 1);
    assert_eq!(list["tasks"][0]["id"], task_id);

    // A 用 scope=created 可见
    let (_, list_a) = call("GET", "/api/v1/tasks?scope=created", Some(&ta), None).await;
    assert_eq!(list_a["total"], 1);

    // 无关人 C 不可见（all 范围也为 0）
    let tc = token_for(c, "carol");
    let (_, list_c) = call("GET", "/api/v1/tasks?scope=all", Some(&tc), None).await;
    assert_eq!(list_c["total"], 0);
    // C 直接访问详情 → 403
    let (status, _) = call("GET", &format!("/api/v1/tasks/{task_id}"), Some(&tc), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 状态过滤（todo；open 为旧版别名）
    let (_, open) = call("GET", "/api/v1/tasks?status=todo", Some(&tb), None).await;
    assert_eq!(open["total"], 1);
    let (_, open_alias) = call("GET", "/api/v1/tasks?status=open", Some(&tb), None).await;
    assert_eq!(open_alias["total"], 1);
    let (_, done) = call("GET", "/api/v1/tasks?status=done", Some(&tb), None).await;
    assert_eq!(done["total"], 0);

    // 模糊搜索
    let (_, hit) = call("GET", "/api/v1/tasks?q=周会", Some(&tb), None).await;
    assert_eq!(hit["total"], 1);
    let (_, miss) = call("GET", "/api/v1/tasks?q=不存在词", Some(&tb), None).await;
    assert_eq!(miss["total"], 0);
}

#[tokio::test]
async fn complete_and_reopen() {
    let a = Uuid::new_v4();
    let t = token_for(a, "alice");
    let (_, created) = call(
        "POST",
        "/api/v1/tasks",
        Some(&t),
        json!({"title": "完成测试"}),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();

    // 标记完成
    let (status, done) = call(
        "PATCH",
        &format!("/api/v1/tasks/{id}"),
        Some(&t),
        json!({"status": "done"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(done["status"], "done");
    assert!(!done["done_at"].is_null());

    // 重开（open 别名 → todo）
    let (_, open) = call(
        "PATCH",
        &format!("/api/v1/tasks/{id}"),
        Some(&t),
        json!({"status": "open"}),
    )
    .await;
    assert_eq!(open["status"], "todo");
    assert!(open["done_at"].is_null());

    // 进行中（三态）
    let (_, doing) = call(
        "PATCH",
        &format!("/api/v1/tasks/{id}"),
        Some(&t),
        json!({"status": "doing"}),
    )
    .await;
    assert_eq!(doing["status"], "doing");
    assert!(doing["done_at"].is_null());
}

#[tokio::test]
async fn flowtask_fields_and_comments() {
    let a = Uuid::new_v4();
    let t = token_for(a, "alice");

    // 创建带项目/标签/星标
    let (status, created) = call(
        "POST",
        "/api/v1/tasks",
        Some(&t),
        json!({
            "title": "完成 Q4 产品需求文档",
            "project": "工作",
            "tags": ["紧急"],
            "starred": true,
            "priority": "high",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["project"], "工作");
    assert_eq!(created["tags"], json!(["紧急"]));
    assert_eq!(created["starred"], true);
    assert_eq!(created["status"], "todo");
    let id = created["id"].as_str().unwrap().to_string();

    // 更新：标签替换 + 取消星标 + 清除项目 + 子任务
    let (status, up) = call(
        "PATCH",
        &format!("/api/v1/tasks/{id}"),
        Some(&t),
        json!({
            "tags": [],
            "starred": false,
            "project": null,
            "subtasks": [{"title": "收集用户反馈", "done": true}, {"title": "编写 PRD"}],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(up["tags"], json!([]));
    assert_eq!(up["starred"], false);
    assert!(up["project"].is_null());
    assert_eq!(up["subtasks"].as_array().unwrap().len(), 2);
    assert_eq!(up["subtasks"][0]["done"], true);

    // 评论：追加（作者缺省=令牌用户名）+ 删除
    let (status, with_c) = call(
        "POST",
        &format!("/api/v1/tasks/{id}/comments"),
        Some(&t),
        json!({"text": "第二部分需要补充异常场景"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(with_c["comments"].as_array().unwrap().len(), 1);
    assert_eq!(with_c["comments"][0]["author"], "alice");
    let cid = with_c["comments"][0]["id"].as_str().unwrap().to_string();

    let (status, no_c) = call(
        "DELETE",
        &format!("/api/v1/tasks/{id}/comments/{cid}"),
        Some(&t),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(no_c["comments"].as_array().unwrap().len(), 0);

    // 空评论被拒
    let (status, _) = call(
        "POST",
        &format!("/api/v1/tasks/{id}/comments"),
        Some(&t),
        json!({"text": "   "}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 标签数超限被拒
    let many: Vec<Value> = (0..9).map(|i| json!(format!("t{i}"))).collect();
    let (status, _) = call(
        "POST",
        "/api/v1/tasks",
        Some(&t),
        json!({"title": "x", "tags": many}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn patch_fields_and_clear_due() {
    let a = Uuid::new_v4();
    let t = token_for(a, "alice");
    let (_, created) = call(
        "POST",
        "/api/v1/tasks",
        Some(&t),
        json!({"title": "v1", "due_at": 1893456000000i64}),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();

    // 改标题 + 优先级 + 清除截止时间（due_at: null）
    let (status, up) = call(
        "PATCH",
        &format!("/api/v1/tasks/{id}"),
        Some(&t),
        json!({"title": "v2", "priority": "low", "due_at": null}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(up["title"], "v2");
    assert_eq!(up["priority"], "low");
    assert!(up["due_at"].is_null());
}

#[tokio::test]
async fn validation_errors() {
    let a = Uuid::new_v4();
    let t = token_for(a, "alice");

    // 空标题
    let (status, body) = call("POST", "/api/v1/tasks", Some(&t), json!({"title": "   "})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], 5001);

    // 非法优先级
    let (status, _) = call(
        "POST",
        "/api/v1/tasks",
        Some(&t),
        json!({"title": "x", "priority": "urgent!"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 非法 scope
    let (status, _) = call("GET", "/api/v1/tasks?scope=nope", Some(&t), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 不存在 → 404
    let (status, _) = call(
        "GET",
        &format!("/api/v1/tasks/{}", Uuid::new_v4()),
        Some(&t),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_flow() {
    let a = Uuid::new_v4();
    let t = token_for(a, "alice");
    let (_, created) = call("POST", "/api/v1/tasks", Some(&t), json!({"title": "删我"})).await;
    let id = created["id"].as_str().unwrap().to_string();

    let (status, _) = call("DELETE", &format!("/api/v1/tasks/{id}"), Some(&t), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call("GET", &format!("/api/v1/tasks/{id}"), Some(&t), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cursor_round_trip() {
    let token = token_for(Uuid::new_v4(), "cursor");
    for title in ["one", "two"] {
        call(
            "POST",
            "/api/v1/tasks",
            Some(&token),
            json!({"title":title}),
        )
        .await;
    }
    let (_, first) = call("GET", "/api/v1/tasks?limit=1", Some(&token), None).await;
    let encoded: String = first["next_cursor"]
        .as_str()
        .unwrap()
        .bytes()
        .map(|b| format!("%{b:02X}"))
        .collect();
    let uri = format!("/api/v1/tasks?limit=1&cursor={encoded}");
    let (status, last) = call("GET", &uri, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(last["total"], 2);
    assert_eq!(last["tasks"].as_array().unwrap().len(), 1);
    assert_ne!(first["tasks"][0]["id"], last["tasks"][0]["id"]);
    assert!(last["next_cursor"].is_null());
    for invalid in [format!("{uri}&offset=1"), "/api/v1/tasks?cursor=bad".into()] {
        assert_eq!(
            call("GET", &invalid, Some(&token), None).await.0,
            StatusCode::BAD_REQUEST
        );
    }
}
