use super::*;
// ==================== 客户端（品牌）配置 ====================

/// LOGO base64 文本长度上限（约对应 300KB 二进制）
pub(super) const LOGO_MAX_CHARS: usize = 400_000;

/// 客户端品牌配置：软件名称 / 公司名称 / LOGO（员工端登录页、侧边栏、浏览器标题）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BrandConfig {
    pub app_name: String,
    pub company_name: String,
    /// LOGO：data URL（data:image/...;base64,...）；None = 内置默认图标
    pub logo: Option<String>,
}

impl Default for BrandConfig {
    fn default() -> Self {
        Self {
            app_name: "企业通讯助手".into(),
            company_name: String::new(),
            logo: None,
        }
    }
}

/// 品牌配置更新请求体（None = 保持原值；logo 空串 = 移除 LOGO）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BrandConfigPatch {
    pub app_name: Option<String>,
    pub company_name: Option<String>,
    pub logo: Option<String>,
}

/// LOGO 清洗校验：必须为图片 data URL 且不超过大小上限
fn clean_logo(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if !t.starts_with("data:image/") || !t.contains(";base64,") {
        return Err("LOGO 需为图片文件（支持 PNG/JPG/SVG 等浏览器可显示的格式）".into());
    }
    if t.chars().count() > LOGO_MAX_CHARS {
        return Err("LOGO 过大，请控制在 300KB 以内".into());
    }
    Ok(Some(t.to_string()))
}

/// 品牌配置存储（data/brand.json；员工端经网关公开读取，登录前可用）
pub struct BrandConfigStore {
    path: PathBuf,
    data: Mutex<BrandConfig>,
}

impl BrandConfigStore {
    /// 加载配置（文件缺失/损坏 → 默认品牌）
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<BrandConfig>(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self) -> BrandConfig {
        lock(&self.data).clone()
    }

    /// 部分更新并持久化；校验失败返回 Err（消息可直接展示给用户）
    pub fn apply_patch(&self, patch: &BrandConfigPatch) -> anyhow::Result<BrandConfig> {
        let mut guard = lock(&self.data);
        let c = Self::patched(guard.clone(), patch)?;
        crate::fsutil::write_private(&self.path, &serde_json::to_vec_pretty(&c)?)?;
        *guard = c.clone();
        Ok(c)
    }
    pub fn apply_center(&self, base: &BrandConfig, patch: &BrandConfigPatch) -> anyhow::Result<()> {
        let mut guard = lock(&self.data);
        let mut next = Self::patched(base.clone(), patch)?;
        next.logo = guard.logo.clone();
        *guard = next;
        Ok(())
    }
    fn patched(mut c: BrandConfig, patch: &BrandConfigPatch) -> anyhow::Result<BrandConfig> {
        if let Some(v) = &patch.app_name {
            let v = v.trim().to_string();
            let len = v.chars().count();
            if len == 0 || len > 32 {
                anyhow::bail!("软件名称需 1~32 字");
            }
            c.app_name = v;
        }
        if let Some(v) = &patch.company_name {
            let v = v.trim().to_string();
            if v.chars().count() > 32 {
                anyhow::bail!("公司名称不超过 32 字");
            }
            c.company_name = v;
        }
        if let Some(v) = &patch.logo {
            c.logo = clean_logo(v).map_err(anyhow::Error::msg)?;
        }
        Ok(c)
    }
}
