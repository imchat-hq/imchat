//! ai-service 端到端测试：摄取 → 列表 → RAG 问答（SSE）→ 权限隔离 → 删除
//!
//! 用 tower oneshot 直接打 router；知识库用临时目录；LLM 关闭（摘录式回答，确定性）。

use ai_service::embed::HashEmbedder;
use ai_service::kb::KbStore;
use ai_service::llm::LlmGateway;
use ai_service::routes;
use ai_service::AppState;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::config::{AiSettings, JwtConfig, KbConfig, LlmConfig, ServerConfig};
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "test-ai-secret";

fn jwt_cfg() -> JwtConfig {
    JwtConfig {
        secret: SECRET.into(),
        ttl_secs: 3600,
        idle_ttl_secs: 1800,
    }
}

fn issue_token(user_id: Uuid, username: &str, dept: &str, roles: &[&str]) -> String {
    common::jwt::issue(
        &jwt_cfg(),
        username,
        dept,
        &roles.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        user_id,
    )
    .unwrap()
    .0
}

fn zhangming_token() -> String {
    issue_token(Uuid::from_u128(2), "zhangming", "产品部", &["user"])
}
fn wangfang_token() -> String {
    issue_token(Uuid::from_u128(3), "wangfang", "人事部", &["hr"])
}
fn admin_token() -> String {
    issue_token(Uuid::from_u128(1), "admin", "IT", &["admin"])
}

/// 极简临时目录
struct TempDir {
    path: std::path::PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "eim-ai-e2e-{}-{}-{}",
            tag,
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

async fn app(dir: &TempDir) -> axum::Router {
    let settings = AiSettings {
        server: ServerConfig {
            addr: "127.0.0.1:0".into(),
        },
        jwt: jwt_cfg(),
        llm: LlmConfig {
            enabled: false,
            ..Default::default()
        },
        kb: KbConfig {
            dir: dir.path.to_string_lossy().into(),
            ..Default::default()
        },
    };
    let embedder = Arc::new(HashEmbedder::new(256));
    let store = Arc::new(
        KbStore::new(&settings.kb.dir, embedder, settings.kb.clone())
            .await
            .unwrap(),
    );
    let state = AppState {
        kb: store,
        llm: Arc::new(LlmGateway::new(settings.llm.clone())),
        settings: Arc::new(settings),
    };
    routes::router(state)
}

const BOUNDARY: &str = "----aimekbboundary77";

/// multipart：file + 可选 visible_roles
fn ingest_body(file_name: &str, content: &[u8], visible_roles: Option<&str>) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: text/markdown\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(b"\r\n");
    if let Some(roles) = visible_roles {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"visible_roles\"\r\n\r\n{roles}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}

fn ingest_req(token: &str, file_name: &str, content: &[u8], roles: Option<&str>) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/api/v1/ai/kb/documents")
        .header("authorization", format!("Bearer {token}"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(ingest_body(file_name, content, roles)))
        .unwrap()
}

fn chat_req(token: &str, question: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/api/v1/ai/chat")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({ "question": question }).to_string(),
        ))
        .unwrap()
}

async fn body_string(resp: axum::response::Response) -> String {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8_lossy(&bytes).into_owned()
}

const KB_DOC: &str = "# 考勤制度\n\n公司年假制度：入职满一年的员工享有 5 天年假。\n年假申请需要在 OA 系统提前 3 个工作日提交。\n";

const SALARY_DOC: &str = "# 薪酬\n\n产品部 P5 月薪区间为 20k-30k。\n";

#[tokio::test]
async fn kb_endpoints_require_auth() {
    let dir = TempDir::new("auth");
    let router = app(&dir).await;
    let resp = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/ai/kb/documents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    assert_eq!(v["code"], 1006);
}

#[tokio::test]
async fn ingest_list_and_chat_with_citations() {
    let dir = TempDir::new("main");
    let router = app(&dir).await;

    // 摄取（仅管理员可维护知识库）
    let resp = router
        .clone()
        .oneshot(ingest_req(
            &admin_token(),
            "考勤制度.md",
            KB_DOC.as_bytes(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    let doc_id = v["document"]["doc_id"].as_str().unwrap().to_string();
    assert_eq!(v["document"]["name"], "考勤制度.md");
    assert!(v["document"]["chunk_count"].as_u64().unwrap() >= 1);

    // 列表
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/ai/kb/documents")
                .header("authorization", format!("Bearer {}", zhangming_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    assert_eq!(v["documents"].as_array().unwrap().len(), 1);
    assert_eq!(v["documents"][0]["doc_id"].as_str().unwrap(), doc_id);

    // 问答：SSE 含 citations（溯源文档名）+ answer + done
    let resp = router
        .clone()
        .oneshot(chat_req(&zhangming_token(), "年假怎么申请？"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()["content-type"],
        "text/event-stream; charset=utf-8"
    );
    let sse = body_string(resp).await;
    assert!(sse.contains("event: citations"), "缺 citations 事件: {sse}");
    assert!(sse.contains("考勤制度.md"), "引用缺文档名: {sse}");
    assert!(sse.contains("event: answer"), "缺 answer 事件");
    assert!(
        sse.contains("\"mode\":\"extractive\""),
        "LLM 关闭时应为摘录式: {sse}"
    );
    assert!(sse.contains("event: done"), "缺 done 事件");
    assert!(sse.contains("confidence"), "缺置信度");
}

#[tokio::test]
async fn role_isolation_and_admin_override() {
    let dir = TempDir::new("role");
    let router = app(&dir).await;

    // 仅 user 角色可见
    let resp = router
        .clone()
        .oneshot(ingest_req(
            &admin_token(),
            "薪酬保密.md",
            SALARY_DOC.as_bytes(),
            Some("user"),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    // 同时存在全员可见文档（E2E 回归：跨部门查询不得因哈希碰撞误命中它）
    let resp = router
        .clone()
        .oneshot(ingest_req(
            &admin_token(),
            "考勤.md",
            KB_DOC.as_bytes(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);

    // user 角色（zhangming）：可见 → 有引用
    let sse = body_string(
        router
            .clone()
            .oneshot(chat_req(&zhangming_token(), "产品部 P5 月薪多少？"))
            .await
            .unwrap(),
    )
    .await;
    assert!(sse.contains("event: citations"), "user 角色应可见: {sse}");
    assert!(sse.contains("薪酬保密.md"));
    assert!(sse.contains("\"mode\":\"extractive\""));

    // hr 角色（wangfang）：不可见 → 降级 no_basis，且不泄露文档内容
    // （查询词与全员可见的考勤文档无词面重叠，不得因向量碰撞误命中）
    let sse = body_string(
        router
            .clone()
            .oneshot(chat_req(&wangfang_token(), "产品部 P5 月薪多少？"))
            .await
            .unwrap(),
    )
    .await;
    assert!(sse.contains("\"mode\":\"no_basis\""), "跨角色应降级: {sse}");
    assert!(!sse.contains("20k-30k"), "越权内容泄露！");
    assert!(!sse.contains("薪酬保密"), "越权文档名泄露！");
    assert!(!sse.contains("考勤.md"), "无关文档误命中！");

    // 列表同样按角色过滤：hr 仅能看到全员可见文档，不能枚举受限文档元数据
    let list_names = |token: String, router: axum::Router| async move {
        let resp = router
            .oneshot(
                Request::builder()
                    .uri("/api/v1/ai/kb/documents")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let v: serde_json::Value =
            serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
        v["documents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let user_docs = list_names(zhangming_token(), router.clone()).await;
    assert!(user_docs.contains(&"薪酬保密.md".to_string()));
    let hr_docs = list_names(wangfang_token(), router.clone()).await;
    assert!(
        !hr_docs.contains(&"薪酬保密.md".to_string()),
        "受限文档不应出现在列表中"
    );
    assert!(hr_docs.contains(&"考勤.md".to_string()));

    // admin：可见全部
    let sse = body_string(
        router
            .clone()
            .oneshot(chat_req(&admin_token(), "产品部 P5 月薪多少？"))
            .await
            .unwrap(),
    )
    .await;
    assert!(sse.contains("薪酬保密.md"), "admin 应可见全部: {sse}");
}

#[tokio::test]
async fn non_admin_cannot_manage_kb() {
    let dir = TempDir::new("rbac");
    let router = app(&dir).await;

    // 普通用户上传 → 403 / 1007
    let resp = router
        .clone()
        .oneshot(ingest_req(
            &zhangming_token(),
            "越权文档.md",
            KB_DOC.as_bytes(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    assert_eq!(v["code"], 1007);

    // 管理员上传后再验证普通用户不能删除
    let resp = router
        .clone()
        .oneshot(ingest_req(
            &admin_token(),
            "制度.md",
            KB_DOC.as_bytes(),
            None,
        ))
        .await
        .unwrap();
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    let doc_id = v["document"]["doc_id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/ai/kb/documents/{doc_id}"))
                .header("authorization", format!("Bearer {}", zhangming_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 普通用户仍可查询（问答接口不受影响）
    let resp = router
        .clone()
        .oneshot(chat_req(&zhangming_token(), "年假怎么申请？"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn unsupported_type_rejected() {
    let dir = TempDir::new("type");
    let router = app(&dir).await;
    let resp = router
        .oneshot(ingest_req(
            &admin_token(),
            "报表.doc",
            b"\xd0\xcf\x11\xe0fake",
            None,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    assert_eq!(v["code"], 3002);
}

#[tokio::test]
async fn delete_document_flow() {
    let dir = TempDir::new("del");
    let router = app(&dir).await;

    let resp = router
        .clone()
        .oneshot(ingest_req(&admin_token(), "a.md", KB_DOC.as_bytes(), None))
        .await
        .unwrap();
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    let doc_id = v["document"]["doc_id"].as_str().unwrap().to_string();

    // 删除 → 204
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/ai/kb/documents/{doc_id}"))
                .header("authorization", format!("Bearer {}", admin_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);

    // 再删 → 404
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/ai/kb/documents/{doc_id}"))
                .header("authorization", format!("Bearer {}", admin_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // 问答不再命中
    let sse = body_string(
        router
            .clone()
            .oneshot(chat_req(&admin_token(), "年假怎么申请？"))
            .await
            .unwrap(),
    )
    .await;
    assert!(
        sse.contains("\"mode\":\"no_basis\""),
        "删除后应无依据: {sse}"
    );
}

#[tokio::test]
async fn empty_question_rejected() {
    let dir = TempDir::new("empty");
    let router = app(&dir).await;
    let resp = router
        .oneshot(chat_req(&admin_token(), "   "))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let v: serde_json::Value =
        serde_json::from_slice(&body_string(resp).await.into_bytes()).unwrap();
    assert_eq!(v["code"], 5001);
}

#[tokio::test]
async fn healthz_is_public() {
    let dir = TempDir::new("health");
    let router = app(&dir).await;
    let resp = router
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn two_indexes_follow_publication_and_deletion() {
    use ai_service::kb::Visibility;
    let dir = TempDir::new("replicas");
    let open = || {
        KbStore::new(
            &dir.path,
            Arc::new(HashEmbedder::new(256)),
            KbConfig::default(),
        )
    };
    let a = open().await.unwrap();
    let b = open().await.unwrap();
    let doc = a
        .ingest(
            "考勤.md",
            KB_DOC.as_bytes(),
            Uuid::new_v4(),
            Visibility::All,
        )
        .await
        .unwrap();
    assert!(b.get_doc(doc.doc_id).await.is_some());
    assert!(!b.search("考勤", &[], 5).await.is_empty());
    assert!(a.delete(doc.doc_id).await.unwrap());
    assert!(b.search("考勤", &[], 5).await.is_empty());
    assert!(b.list().await.is_empty());
    assert!(open().await.unwrap().get_doc(doc.doc_id).await.is_none());
}

#[tokio::test]
async fn unfinished_cleanup_remains_invisible_and_retries() {
    use ai_service::kb::Visibility;
    let dir = TempDir::new("retry");
    let store = KbStore::new(
        &dir.path,
        Arc::new(HashEmbedder::new(256)),
        KbConfig::default(),
    )
    .await
    .unwrap();
    let doc = store
        .ingest(
            "考勤.md",
            KB_DOC.as_bytes(),
            Uuid::new_v4(),
            Visibility::All,
        )
        .await
        .unwrap();
    let txt = dir.path.join("docs").join(format!("{}.txt", doc.doc_id));
    std::fs::remove_file(&txt).unwrap();
    std::fs::create_dir(&txt).unwrap();
    assert!(store.delete(doc.doc_id).await.is_err());
    assert!(store.list().await.is_empty());
    std::fs::remove_dir(&txt).unwrap();
    assert!(store.list().await.is_empty());
    assert!(!txt.with_extension("deleting").exists());
}
