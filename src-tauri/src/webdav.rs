use crate::error::AppError;
use crate::sync_vault::{SyncEntry, SyncTransport};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::blocking::{Body, Client, Response};
use reqwest::{Method, StatusCode};
use std::collections::HashSet;
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use url::Url;

const SEGMENT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub struct WebDavTransport {
    base_url: String,
    base_decoded_path: String,
    username: String,
    password: String,
    client: Client,
    known_dirs: Mutex<HashSet<String>>,
}

impl WebDavTransport {
    pub fn new(raw_url: &str, username: &str, password: &str) -> Result<Self, AppError> {
        let trimmed = raw_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return Err(AppError::InvalidInput("请输入 WebDAV 服务器地址".into()));
        }
        let parsed = Url::parse(trimmed)
            .map_err(|_| AppError::InvalidInput("WebDAV 地址格式无效，需以 http:// 或 https:// 开头".into()))?;
        match parsed.scheme() {
            "http" | "https" => {}
            _ => {
                return Err(AppError::InvalidInput(
                    "WebDAV 地址仅支持 http:// 或 https:// 协议".into(),
                ))
            }
        }

        let base_url = parsed.as_str().trim_end_matches('/').to_string();
        let base_decoded_path = percent_decode_str(parsed.path().trim_end_matches('/'))
            .decode_utf8_lossy()
            .into_owned();

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| AppError::Other(format!("初始化 HTTP 客户端失败: {e}")))?;

        Ok(Self {
            base_url,
            base_decoded_path,
            username: username.trim().to_string(),
            password: password.to_string(),
            client,
            known_dirs: Mutex::new(HashSet::new()),
        })
    }

    fn clean_rel_segments(rel: &str) -> Result<Vec<String>, AppError> {
        let mut out = Vec::new();
        for seg in rel.split(['/', '\\']).filter(|s| !s.is_empty()) {
            if seg == "." || seg == ".." || seg.contains(':') {
                return Err(AppError::InvalidInput(format!("非法同步路径: {rel}")));
            }
            out.push(seg.to_string());
        }
        Ok(out)
    }

    fn build_url(&self, segs: &[String], trailing_slash: bool) -> String {
        if segs.is_empty() {
            return if trailing_slash {
                format!("{}/", self.base_url)
            } else {
                self.base_url.clone()
            };
        }
        let encoded = segs
            .iter()
            .map(|s| utf8_percent_encode(s, SEGMENT_ENCODE_SET).to_string())
            .collect::<Vec<_>>()
            .join("/");
        if trailing_slash {
            format!("{}/{}/", self.base_url, encoded)
        } else {
            format!("{}/{}", self.base_url, encoded)
        }
    }

    fn apply_auth(&self, req: reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder {
        if self.username.is_empty() && self.password.is_empty() {
            req
        } else {
            req.basic_auth(
                &self.username,
                if self.password.is_empty() {
                    None
                } else {
                    Some(&self.password)
                },
            )
        }
    }

    fn map_http_error(status: StatusCode, action: &str) -> AppError {
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => AppError::InvalidInput(
                "WebDAV 认证失败，请检查用户名与应用密码（坚果云请使用第三方应用密码）".into(),
            ),
            StatusCode::TOO_MANY_REQUESTS => {
                AppError::Other("WebDAV 请求过于频繁（429），请稍后重试".into())
            }
            _ => AppError::Other(format!("{action}失败（HTTP {}）", status.as_u16())),
        }
    }

    fn send_with_retry<F>(&self, mut make_req: F, action: &str) -> Result<Response, AppError>
    where
        F: FnMut() -> Result<reqwest::blocking::RequestBuilder, AppError>,
    {
        for attempt in 0..2 {
            let req = self.apply_auth(make_req()?);
            match req.send() {
                Ok(resp) => {
                    let status = resp.status();
                    if attempt == 0
                        && matches!(
                            status,
                            StatusCode::TOO_MANY_REQUESTS
                                | StatusCode::BAD_GATEWAY
                                | StatusCode::SERVICE_UNAVAILABLE
                                | StatusCode::GATEWAY_TIMEOUT
                        )
                    {
                        let retry_secs = resp
                            .headers()
                            .get(reqwest::header::RETRY_AFTER)
                            .and_then(|v| v.to_str().ok())
                            .and_then(|s| s.trim().parse::<u64>().ok())
                            .map(|s| s.clamp(1, 15));
                        let delay = retry_secs
                            .map(Duration::from_secs)
                            .unwrap_or_else(|| Duration::from_millis(500));
                        std::thread::sleep(delay);
                        continue;
                    }
                    return Ok(resp);
                }
                Err(err) => {
                    if attempt == 0 && (err.is_timeout() || err.is_connect()) {
                        std::thread::sleep(Duration::from_millis(400));
                        continue;
                    }
                    return Err(AppError::Other(format!("{action}网络异常: {err}")));
                }
            }
        }
        Err(AppError::Other(format!("{action}失败")))
    }

    fn mkcol_url(&self, url: &str) -> Result<StatusCode, AppError> {
        let mkcol = Method::from_bytes(b"MKCOL")
            .map_err(|e| AppError::Other(format!("MKCOL 方法构造失败: {e}")))?;
        let resp = self.send_with_retry(
            || Ok(self.client.request(mkcol.clone(), url)),
            "创建远端目录",
        )?;
        Ok(resp.status())
    }

    fn ensure_base_url_exists(&self) -> Result<(), AppError> {
        let root_dir_url = format!("{}/", self.base_url);
        let propfind = Method::from_bytes(b"PROPFIND")
            .map_err(|e| AppError::Other(format!("PROPFIND 方法构造失败: {e}")))?;
        let pf_body = r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/></D:prop></D:propfind>"#;
        let pf_resp = self.send_with_retry(
            || {
                Ok(self
                    .client
                    .request(propfind.clone(), &root_dir_url)
                    .header("Depth", "0")
                    .header("Content-Type", "application/xml; charset=utf-8")
                    .body(pf_body))
            },
            "检查远端根目录",
        )?;
        let pf_st = pf_resp.status();
        if pf_st.is_success() || pf_st.as_u16() == 207 {
            return Ok(());
        }
        if matches!(pf_st, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(Self::map_http_error(pf_st, "访问远端根目录"));
        }

        let st = self.mkcol_url(&root_dir_url)?;
        if st.is_success()
            || st == StatusCode::METHOD_NOT_ALLOWED
            || st == StatusCode::MOVED_PERMANENTLY
            || st == StatusCode::FOUND
        {
            return Ok(());
        }
        if st == StatusCode::CONFLICT {
            // Intermediate parent segments inside base_url do not exist yet; try walking them.
            let Ok(mut parsed) = Url::parse(&self.base_url) else {
                return Err(Self::map_http_error(st, "创建远端根目录"));
            };
            let path_segs: Vec<String> = parsed
                .path_segments()
                .map(|it| {
                    it.filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let mut prefix = String::new();
            for (idx, seg) in path_segs.iter().enumerate() {
                prefix.push('/');
                prefix.push_str(seg);
                parsed.set_path(&format!("{prefix}/"));
                let cur_st = self.mkcol_url(parsed.as_str())?;
                if cur_st == StatusCode::UNAUTHORIZED {
                    return Err(Self::map_http_error(cur_st, "创建远端根目录"));
                }
                let is_last = idx + 1 == path_segs.len();
                // Mount roots like `/dav/` often return 403/405 to MKCOL even when writable below;
                // only treat 403 on the final target directory itself as permission denied.
                if is_last && cur_st == StatusCode::FORBIDDEN {
                    return Err(Self::map_http_error(cur_st, "创建远端根目录"));
                }
            }
            let final_st = self.mkcol_url(&root_dir_url)?;
            if final_st.is_success()
                || final_st == StatusCode::METHOD_NOT_ALLOWED
                || final_st == StatusCode::MOVED_PERMANENTLY
                || final_st == StatusCode::FOUND
            {
                return Ok(());
            }
            return Err(Self::map_http_error(final_st, "创建远端根目录"));
        }
        Err(Self::map_http_error(st, "创建远端根目录"))
    }

    fn ensure_segments(&self, segs: &[String]) -> Result<(), AppError> {
        if let Ok(guard) = self.known_dirs.lock() {
            let key = segs.join("/");
            if guard.contains(&key) {
                return Ok(());
            }
        }

        if segs.is_empty() {
            self.ensure_base_url_exists()?;
            if let Ok(mut guard) = self.known_dirs.lock() {
                guard.insert(String::new());
            }
            return Ok(());
        }

        let mut base_checked = false;
        let mut cur_segs = Vec::with_capacity(segs.len());
        for seg in segs {
            cur_segs.push(seg.clone());
            let key = cur_segs.join("/");
            if let Ok(guard) = self.known_dirs.lock() {
                if guard.contains(&key) {
                    continue;
                }
            }
            let dir_url = self.build_url(&cur_segs, true);
            let mut st = self.mkcol_url(&dir_url)?;
            if st == StatusCode::CONFLICT && !base_checked {
                self.ensure_base_url_exists()?;
                base_checked = true;
                st = self.mkcol_url(&dir_url)?;
            }
            if st.is_success()
                || st == StatusCode::METHOD_NOT_ALLOWED
                || st == StatusCode::MOVED_PERMANENTLY
                || st == StatusCode::FOUND
            {
                if let Ok(mut guard) = self.known_dirs.lock() {
                    guard.insert(key);
                }
            } else {
                return Err(Self::map_http_error(st, "创建远端目录"));
            }
        }
        Ok(())
    }

    pub fn test_connection(&self) -> Result<String, AppError> {
        let propfind = Method::from_bytes(b"PROPFIND")
            .map_err(|e| AppError::Other(format!("PROPFIND 方法构造失败: {e}")))?;
        let url = format!("{}/", self.base_url);
        let body = r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/></D:prop></D:propfind>"#;
        let resp = self.send_with_retry(
            || {
                Ok(self
                    .client
                    .request(propfind.clone(), &url)
                    .header("Depth", "0")
                    .header("Content-Type", "application/xml; charset=utf-8")
                    .body(body))
            },
            "连接 WebDAV",
        )?;

        let status = resp.status();
        if status.is_success() || status.as_u16() == 207 {
            return Ok("WebDAV 连接成功".into());
        }
        if status == StatusCode::NOT_FOUND {
            self.ensure_base_url_exists()?;
            return Ok("WebDAV 连接成功，已自动创建远端同步目录".into());
        }
        Err(Self::map_http_error(status, "测试 WebDAV 连接"))
    }
}

fn parse_propfind_entries(
    xml_text: &str,
    base_decoded_path: &str,
    rel_clean: &str,
) -> Result<Vec<SyncEntry>, AppError> {
    let target_decoded = if rel_clean.is_empty() {
        base_decoded_path.trim_end_matches('/').to_string()
    } else {
        format!(
            "{}/{}",
            base_decoded_path.trim_end_matches('/'),
            rel_clean.trim_matches('/')
        )
    };

    let mut reader = Reader::from_str(xml_text);
    reader.config_mut().trim_text(true);

    let mut entries = Vec::new();
    let mut in_response = false;
    let mut active_tag: Option<&'static str> = None;
    let mut cur_href = String::new();
    let mut cur_is_dir = false;
    let mut cur_size = 0u64;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = e.local_name();
                let tag = local.as_ref();
                if tag.eq_ignore_ascii_case("response") {
                    in_response = true;
                    cur_href.clear();
                    cur_is_dir = false;
                    cur_size = 0;
                    active_tag = None;
                } else if in_response {
                    if tag.eq_ignore_ascii_case("href") {
                        active_tag = Some("href");
                    } else if tag.eq_ignore_ascii_case("getcontentlength") {
                        active_tag = Some("size");
                    } else if tag.eq_ignore_ascii_case("collection") {
                        cur_is_dir = true;
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if in_response && e.local_name().as_ref().eq_ignore_ascii_case("collection") {
                    cur_is_dir = true;
                }
            }
            Ok(Event::Text(e)) => {
                if in_response {
                    if let Some(kind) = active_tag {
                        let txt = e.as_ref();
                        match kind {
                            "href" => cur_href.push_str(txt),
                            "size" => {
                                if let Ok(v) = txt.trim().parse::<u64>() {
                                    cur_size = v;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if in_response && active_tag == Some("href") {
                    let ref_str: &str = e.as_ref();
                    match ref_str {
                        "amp" => cur_href.push('&'),
                        "lt" => cur_href.push('<'),
                        "gt" => cur_href.push('>'),
                        "quot" => cur_href.push('"'),
                        "apos" => cur_href.push('\''),
                        other => {
                            if let Some(hex) = other.strip_prefix("#x").or_else(|| other.strip_prefix("#X")) {
                                if let Some(ch) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                                    cur_href.push(ch);
                                }
                            } else if let Some(dec) = other.strip_prefix('#') {
                                if let Some(ch) = dec.parse::<u32>().ok().and_then(char::from_u32) {
                                    cur_href.push(ch);
                                }
                            }
                        }
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if in_response {
                    if let Some(kind) = active_tag {
                        let txt: &str = e.as_ref();
                        match kind {
                            "href" => cur_href.push_str(txt),
                            "size" => {
                                if let Ok(v) = txt.trim().parse::<u64>() {
                                    cur_size = v;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name();
                let tag = local.as_ref();
                if tag.eq_ignore_ascii_case("href")
                    || tag.eq_ignore_ascii_case("getcontentlength")
                {
                    active_tag = None;
                } else if tag.eq_ignore_ascii_case("response") {
                    in_response = false;
                    active_tag = None;
                    let raw_path = Url::parse(cur_href.trim())
                        .map(|u| u.path().to_string())
                        .unwrap_or_else(|_| cur_href.trim().to_string());
                    let decoded_path = percent_decode_str(&raw_path)
                        .decode_utf8_lossy()
                        .trim_end_matches('/')
                        .to_string();

                    if decoded_path == target_decoded {
                        continue;
                    }
                    let parent_decoded = decoded_path
                        .rsplit_once('/')
                        .map(|(p, _)| p)
                        .unwrap_or("");
                    if parent_decoded != target_decoded {
                        continue;
                    }
                    let name = decoded_path.rsplit('/').next().unwrap_or("").to_string();
                    if name.is_empty() || name.starts_with(".modvault_tmp_") {
                        continue;
                    }
                    let rel_path = if rel_clean.is_empty() {
                        name.clone()
                    } else {
                        format!("{}/{}", rel_clean.trim_end_matches('/'), name)
                    };
                    entries.push(SyncEntry {
                        name,
                        rel_path,
                        is_dir: cur_is_dir,
                        size_bytes: cur_size,
                    });
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::Other(format!("解析 WebDAV 目录列表失败: {e}")));
            }
            _ => {}
        }
    }

    Ok(entries)
}

impl SyncTransport for WebDavTransport {
    fn ensure_dir(&self, rel: &str) -> Result<(), AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        self.ensure_segments(&segs)
    }

    fn list_dir(&self, rel: &str) -> Result<Vec<SyncEntry>, AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        let rel_clean = segs.join("/");
        let url = self.build_url(&segs, true);
        let propfind = Method::from_bytes(b"PROPFIND")
            .map_err(|e| AppError::Other(format!("PROPFIND 方法构造失败: {e}")))?;
        let body = r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/></D:prop></D:propfind>"#;

        let resp = self.send_with_retry(
            || {
                Ok(self
                    .client
                    .request(propfind.clone(), &url)
                    .header("Depth", "1")
                    .header("Content-Type", "application/xml; charset=utf-8")
                    .body(body))
            },
            "读取远端目录",
        )?;

        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        if !(status.is_success() || status.as_u16() == 207) {
            return Err(Self::map_http_error(status, "读取远端目录"));
        }
        let xml = resp
            .text()
            .map_err(|e| AppError::Other(format!("读取 WebDAV 响应失败: {e}")))?;
        parse_propfind_entries(&xml, &self.base_decoded_path, &rel_clean)
    }

    fn exists(&self, rel: &str) -> Result<bool, AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        let url = self.build_url(&segs, false);
        let resp = self.send_with_retry(|| Ok(self.client.head(&url)), "检查远端文件")?;
        let status = resp.status();
        if status.is_success() {
            return Ok(true);
        }
        if status == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if status == StatusCode::METHOD_NOT_ALLOWED {
            let propfind = Method::from_bytes(b"PROPFIND")
                .map_err(|e| AppError::Other(format!("PROPFIND 方法构造失败: {e}")))?;
            let pf_resp = self.send_with_retry(
                || Ok(self.client.request(propfind.clone(), &url).header("Depth", "0")),
                "检查远端文件",
            )?;
            let ps = pf_resp.status();
            if ps.is_success() || ps.as_u16() == 207 {
                return Ok(true);
            }
            if ps == StatusCode::NOT_FOUND {
                return Ok(false);
            }
            return Err(Self::map_http_error(ps, "检查远端文件"));
        }
        Err(Self::map_http_error(status, "检查远端文件"))
    }

    fn read_bytes(&self, rel: &str) -> Result<Option<Vec<u8>>, AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        let url = self.build_url(&segs, false);
        let resp = self.send_with_retry(|| Ok(self.client.get(&url)), "读取远端文件")?;
        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(Self::map_http_error(status, "读取远端文件"));
        }
        let bytes = resp
            .bytes()
            .map_err(|e| AppError::Other(format!("读取远端数据失败: {e}")))?;
        Ok(Some(bytes.to_vec()))
    }

    fn write_atomic(&self, rel: &str, data: &[u8]) -> Result<(), AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        if segs.is_empty() {
            return Err(AppError::InvalidInput("远端文件路径不能为空".into()));
        }
        if segs.len() > 1 {
            self.ensure_segments(&segs[..segs.len() - 1])?;
        } else {
            self.ensure_segments(&[])?;
        }
        let final_url = self.build_url(&segs, false);
        let mut tmp_segs = segs[..segs.len() - 1].to_vec();
        tmp_segs.push(format!(".modvault_tmp_{}", uuid::Uuid::new_v4()));
        let tmp_url = self.build_url(&tmp_segs, false);

        let put_resp = self.send_with_retry(
            || Ok(self.client.put(&tmp_url).body(data.to_vec())),
            "上传远端数据",
        )?;
        let put_status = put_resp.status();
        if !put_status.is_success() {
            return Err(Self::map_http_error(put_status, "上传远端数据"));
        }

        let move_method = Method::from_bytes(b"MOVE")
            .map_err(|e| AppError::Other(format!("MOVE 方法构造失败: {e}")))?;
        let move_resp = self.send_with_retry(
            || {
                Ok(self
                    .client
                    .request(move_method.clone(), &tmp_url)
                    .header("Destination", &final_url)
                    .header("Overwrite", "T"))
            },
            "提交远端数据",
        )?;
        let move_status = move_resp.status();
        if move_status.is_success() {
            return Ok(());
        }
        let _ = self.send_with_retry(|| Ok(self.client.delete(&tmp_url)), "清理远端临时文件");
        if matches!(
            move_status,
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED | StatusCode::BAD_REQUEST
        ) {
            let direct_resp = self.send_with_retry(
                || Ok(self.client.put(&final_url).body(data.to_vec())),
                "上传远端数据",
            )?;
            let ds = direct_resp.status();
            if ds.is_success() {
                return Ok(());
            }
            return Err(Self::map_http_error(ds, "上传远端数据"));
        }
        Err(Self::map_http_error(move_status, "提交远端数据"))
    }

    fn copy_file_to_remote(&self, local: &Path, rel: &str) -> Result<(), AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        if segs.is_empty() {
            return Err(AppError::InvalidInput("远端文件路径不能为空".into()));
        }
        if segs.len() > 1 {
            self.ensure_segments(&segs[..segs.len() - 1])?;
        } else {
            self.ensure_segments(&[])?;
        }
        let final_url = self.build_url(&segs, false);
        let mut tmp_segs = segs[..segs.len() - 1].to_vec();
        tmp_segs.push(format!(".modvault_tmp_{}", uuid::Uuid::new_v4()));
        let tmp_url = self.build_url(&tmp_segs, false);

        let file_len = std::fs::metadata(local)?.len();
        let put_resp = self.send_with_retry(
            || {
                let f = File::open(local)?;
                Ok(self.client.put(&tmp_url).body(Body::sized(f, file_len)))
            },
            "上传同步文件",
        )?;
        let put_status = put_resp.status();
        if !put_status.is_success() {
            return Err(Self::map_http_error(put_status, "上传同步文件"));
        }

        let move_method = Method::from_bytes(b"MOVE")
            .map_err(|e| AppError::Other(format!("MOVE 方法构造失败: {e}")))?;
        let move_resp = self.send_with_retry(
            || {
                Ok(self
                    .client
                    .request(move_method.clone(), &tmp_url)
                    .header("Destination", &final_url)
                    .header("Overwrite", "T"))
            },
            "提交同步文件",
        )?;
        let move_status = move_resp.status();
        if move_status.is_success() {
            return Ok(());
        }
        let _ = self.send_with_retry(|| Ok(self.client.delete(&tmp_url)), "清理远端临时文件");
        if matches!(
            move_status,
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED | StatusCode::BAD_REQUEST
        ) {
            let direct_resp = self.send_with_retry(
                || {
                    let f = File::open(local)?;
                    Ok(self.client.put(&final_url).body(Body::sized(f, file_len)))
                },
                "上传同步文件",
            )?;
            let ds = direct_resp.status();
            if ds.is_success() {
                return Ok(());
            }
            return Err(Self::map_http_error(ds, "上传同步文件"));
        }
        Err(Self::map_http_error(move_status, "提交同步文件"))
    }

    fn copy_file_from_remote(&self, rel: &str, local: &Path) -> Result<(), AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        let url = self.build_url(&segs, false);
        let mut resp = self.send_with_retry(|| Ok(self.client.get(&url)), "下载远端文件")?;
        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            return Err(AppError::NotFound(format!("远端缺少文件: {rel}")));
        }
        if !status.is_success() {
            return Err(Self::map_http_error(status, "下载远端文件"));
        }
        if let Some(parent) = local.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = local
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!(".modvault_pull_{}", uuid::Uuid::new_v4()));
        let copy_res: Result<(), AppError> = (|| {
            {
                let mut out = File::create(&tmp)?;
                io::copy(&mut resp, &mut out)
                    .map_err(|e| AppError::Other(format!("写入下载缓存失败: {e}")))?;
            }
            if local.exists() {
                let _ = std::fs::remove_file(local);
            }
            std::fs::rename(&tmp, local)?;
            Ok(())
        })();
        if copy_res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        copy_res
    }

    fn remove_file(&self, rel: &str) -> Result<(), AppError> {
        let segs = Self::clean_rel_segments(rel)?;
        let url = self.build_url(&segs, false);
        let resp = self.send_with_retry(|| Ok(self.client.delete(&url)), "删除远端文件")?;
        let status = resp.status();
        if status.is_success() || status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        Err(Self::map_http_error(status, "删除远端文件"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom_save;
    use crate::db;
    use crate::models::{AppSettings, ImportPatchInput};
    use crate::patch_engine;
    use crate::sync_vault;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tempfile::tempdir;

    struct MockWebDavServer {
        addr: String,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
        saw_move: Arc<AtomicBool>,
    }

    impl Drop for MockWebDavServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = TcpStream::connect(&self.addr);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    impl MockWebDavServer {
        fn start(root: PathBuf, required_user: &str, required_pass: &str) -> Self {
            Self::start_with_options(root, required_user, required_pass, false)
        }

        fn start_with_options(
            root: PathBuf,
            required_user: &str,
            required_pass: &str,
            forbid_dav_root_mkcol: bool,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap().to_string();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_c = Arc::clone(&stop);
            let saw_move = Arc::new(AtomicBool::new(false));
            let saw_move_c = Arc::clone(&saw_move);
            let expected_auth = format!(
                "Basic {}",
                encode_basic(required_user, required_pass)
            );
            let handle = std::thread::spawn(move || {
                while !stop_c.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            handle_http_client(
                                stream,
                                &root,
                                &expected_auth,
                                forbid_dav_root_mkcol,
                                &saw_move_c,
                            );
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                addr,
                stop,
                handle: Some(handle),
                saw_move,
            }
        }
    }

    fn encode_basic(user: &str, pass: &str) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let raw = format!("{user}:{pass}");
        let bytes = raw.as_bytes();
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            let b0 = bytes[i];
            let b1 = if i + 1 < bytes.len() { bytes[i + 1] } else { 0 };
            let b2 = if i + 2 < bytes.len() { bytes[i + 2] } else { 0 };
            out.push(TABLE[(b0 >> 2) as usize] as char);
            out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
            if i + 1 < bytes.len() {
                out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if i + 2 < bytes.len() {
                out.push(TABLE[(b2 & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
            i += 3;
        }
        out
    }

    fn write_http_resp(
        stream: &mut TcpStream,
        status: &str,
        content_type: &str,
        body: &[u8],
    ) {
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    }

    fn map_dav_path(root: &Path, raw_req_path: &str) -> Option<PathBuf> {
        let clean = raw_req_path.split('?').next().unwrap_or("");
        let decoded = percent_decode_str(clean).decode_utf8_lossy().into_owned();
        let stripped = decoded.strip_prefix("/dav")?.trim_matches('/');
        let mut p = root.to_path_buf();
        for seg in stripped.split('/').filter(|s| !s.is_empty()) {
            if seg == ".." || seg == "." {
                return None;
            }
            p.push(seg);
        }
        Some(p)
    }

    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn handle_http_client(
        mut stream: TcpStream,
        root: &Path,
        expected_auth: &str,
        forbid_dav_root_mkcol: bool,
        saw_move: &AtomicBool,
    ) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let req_path = parts.next().unwrap_or("/");

        let mut content_length = 0usize;
        let mut depth = "0".to_string();
        let mut auth = String::new();
        let mut destination = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                if kl == "content-length" {
                    content_length = v.trim().parse().unwrap_or(0);
                } else if kl == "depth" {
                    depth = v.trim().to_string();
                } else if kl == "authorization" {
                    auth = v.trim().to_string();
                } else if kl == "destination" {
                    destination = v.trim().to_string();
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 && reader.read_exact(&mut body).is_err() {
            return;
        }

        if auth != expected_auth {
            write_http_resp(&mut stream, "401 Unauthorized", "text/plain", b"Unauthorized");
            return;
        }

        let Some(disk_path) = map_dav_path(root, req_path) else {
            write_http_resp(&mut stream, "404 Not Found", "text/plain", b"Not Found");
            return;
        };

        match method {
            "MKCOL" => {
                if forbid_dav_root_mkcol
                    && req_path.trim_end_matches('/') == "/dav"
                {
                    write_http_resp(&mut stream, "403 Forbidden", "text/plain", b"Forbidden");
                    return;
                }
                if let Some(parent) = disk_path.parent() {
                    if !parent.is_dir() {
                        write_http_resp(&mut stream, "409 Conflict", "text/plain", b"Conflict");
                        return;
                    }
                }
                if disk_path.is_dir() {
                    write_http_resp(
                        &mut stream,
                        "405 Method Not Allowed",
                        "text/plain",
                        b"Exists",
                    );
                } else {
                    std::fs::create_dir(&disk_path).unwrap();
                    write_http_resp(&mut stream, "201 Created", "text/plain", b"Created");
                }
            }
            "PUT" => {
                if let Some(parent) = disk_path.parent() {
                    if !parent.is_dir() {
                        write_http_resp(&mut stream, "409 Conflict", "text/plain", b"Conflict");
                        return;
                    }
                }
                std::fs::write(&disk_path, &body).unwrap();
                write_http_resp(&mut stream, "201 Created", "text/plain", b"OK");
            }
            "GET" => {
                if disk_path.is_file() {
                    let bytes = std::fs::read(&disk_path).unwrap();
                    write_http_resp(
                        &mut stream,
                        "200 OK",
                        "application/octet-stream",
                        &bytes,
                    );
                } else {
                    write_http_resp(&mut stream, "404 Not Found", "text/plain", b"Not Found");
                }
            }
            "HEAD" => {
                if disk_path.exists() {
                    let len = disk_path.metadata().map(|m| m.len()).unwrap_or(0);
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                } else {
                    write_http_resp(&mut stream, "404 Not Found", "text/plain", b"");
                }
            }
            "DELETE" => {
                if disk_path.is_file() {
                    let _ = std::fs::remove_file(&disk_path);
                    write_http_resp(&mut stream, "204 No Content", "text/plain", b"");
                } else {
                    write_http_resp(&mut stream, "404 Not Found", "text/plain", b"");
                }
            }
            "MOVE" => {
                saw_move.store(true, Ordering::Relaxed);
                let dst_path_str = if let Some(rest) = destination.strip_prefix("http://") {
                    rest.find('/').map(|idx| &rest[idx..]).unwrap_or("/")
                } else if let Some(rest) = destination.strip_prefix("https://") {
                    rest.find('/').map(|idx| &rest[idx..]).unwrap_or("/")
                } else {
                    destination.as_str()
                };
                let Some(dst_disk) = map_dav_path(root, dst_path_str) else {
                    write_http_resp(&mut stream, "400 Bad Request", "text/plain", b"Bad Destination");
                    return;
                };
                if !disk_path.exists() {
                    write_http_resp(&mut stream, "404 Not Found", "text/plain", b"Not Found");
                    return;
                }
                if let Some(parent) = dst_disk.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let existed = dst_disk.exists();
                if existed && dst_disk.is_file() {
                    let _ = std::fs::remove_file(&dst_disk);
                }
                std::fs::rename(&disk_path, &dst_disk).unwrap();
                if existed {
                    write_http_resp(&mut stream, "204 No Content", "text/plain", b"");
                } else {
                    write_http_resp(&mut stream, "201 Created", "text/plain", b"Created");
                }
            }
            "PROPFIND" => {
                if !disk_path.exists() {
                    write_http_resp(&mut stream, "404 Not Found", "text/plain", b"Not Found");
                    return;
                }
                let mut xml = String::from(r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#);
                let clean_href = req_path.trim_end_matches('/');
                let encode_href = |raw_path: &str, is_dir: bool| -> String {
                    let segs = raw_path
                        .split('/')
                        .filter(|s| !s.is_empty())
                        .map(|s| {
                            let dec = percent_decode_str(s).decode_utf8_lossy().into_owned();
                            utf8_percent_encode(&dec, SEGMENT_ENCODE_SET).to_string()
                        })
                        .collect::<Vec<_>>()
                        .join("/");
                    if is_dir {
                        format!("/{segs}/")
                    } else {
                        format!("/{segs}")
                    }
                };
                let self_is_dir = disk_path.is_dir();
                xml.push_str(&format!(
                    "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:resourcetype>{}</D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                    xml_escape(&encode_href(clean_href, self_is_dir)),
                    if self_is_dir { "<D:collection/>" } else { "" }
                ));
                if depth == "1" && self_is_dir {
                    if let Ok(rd) = std::fs::read_dir(&disk_path) {
                        for entry in rd.filter_map(Result::ok) {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            let is_dir = entry.path().is_dir();
                            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                            let child_href = encode_href(&format!("{clean_href}/{name}"), is_dir);
                            xml.push_str(&format!(
                                "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:resourcetype>{}</D:resourcetype><D:getcontentlength>{}</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                                xml_escape(&child_href),
                                if is_dir { "<D:collection/>" } else { "" },
                                len
                            ));
                        }
                    }
                }
                xml.push_str("</D:multistatus>");
                write_http_resp(
                    &mut stream,
                    "207 Multi-Status",
                    "application/xml; charset=utf-8",
                    xml.as_bytes(),
                );
            }
            _ => {
                write_http_resp(&mut stream, "405 Method Not Allowed", "text/plain", b"");
            }
        }
    }

    #[test]
    fn webdav_transport_roundtrip_auth_chinese_paths_and_propfind() {
        let tmp = tempdir().unwrap();
        let dav_root = tmp.path().join("dav_root");
        std::fs::create_dir_all(&dav_root).unwrap();
        let srv = MockWebDavServer::start(dav_root.clone(), "reeve", "app-pass-123");

        let bad_tr = WebDavTransport::new(
            &format!("http://{}/dav/ModVault", srv.addr),
            "reeve",
            "wrong-pass",
        )
        .unwrap();
        assert!(bad_tr
            .test_connection()
            .unwrap_err()
            .to_string()
            .contains("认证失败"));

        let tr = WebDavTransport::new(
            &format!("http://{}/dav/ModVault/子目录/", srv.addr),
            "reeve",
            "app-pass-123",
        )
        .unwrap();
        // Server root does not yet have ModVault/子目录 -> auto-created via MKCOL chain
        let msg = tr.test_connection().unwrap();
        assert!(msg.contains("WebDAV 连接成功"));
        assert!(dav_root.join("ModVault").join("子目录").is_dir());

        tr.write_atomic("中文 测试/配置.json", br#"{"ok":true}"#).unwrap();
        assert!(tr.exists("中文 测试/配置.json").unwrap());
        assert!(!tr.exists("中文 测试/不存在.json").unwrap());

        let local_src = tmp.path().join("payload.bin");
        let payload = vec![0x5Au8; 128 * 1024];
        std::fs::write(&local_src, &payload).unwrap();
        tr.copy_file_to_remote(&local_src, "中文 测试/存档包 01.zip")
            .unwrap();

        let listed = tr.list_dir("中文 测试").unwrap();
        let names: HashSet<String> = listed.iter().map(|e| e.name.clone()).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains("配置.json"));
        assert!(names.contains("存档包 01.zip"));

        let local_dst = tmp.path().join("downloaded.zip");
        tr.copy_file_from_remote("中文 测试/存档包 01.zip", &local_dst)
            .unwrap();
        assert_eq!(std::fs::read(&local_dst).unwrap(), payload);

        tr.remove_file("中文 测试/配置.json").unwrap();
        assert!(!tr.exists("中文 测试/配置.json").unwrap());
    }

    #[test]
    fn two_devices_full_sync_vault_over_webdav_transport() {
        let tmp = tempdir().unwrap();
        let dav_root = tmp.path().join("dav_root");
        std::fs::create_dir_all(&dav_root).unwrap();
        let srv = MockWebDavServer::start(dav_root, "gamer", "token-xyz");
        let dav_url = format!("http://{}/dav/ModVaultSync", srv.addr);

        // Device A
        let db_a = db::init_db(&tmp.path().join("a.db")).unwrap();
        let repo_a = tmp.path().join("repo_a");
        let saves_a = tmp.path().join("saves_a");
        let game_a_dir = tmp.path().join("A_Games").join("Winter");
        let save_a_dir = game_a_dir.join("www").join("save");
        std::fs::create_dir_all(game_a_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_a_dir).unwrap();
        std::fs::write(game_a_dir.join("patchme.dat"), b"ORIG").unwrap();
        std::fs::write(save_a_dir.join("file1.rpgsave"), b"DAV_SAVE_A").unwrap();

        let settings_a = db::update_settings(
            &db_a,
            &AppSettings {
                patch_repo_root: repo_a.to_string_lossy().into_owned(),
                save_backup_root: saves_a.to_string_lossy().into_owned(),
                sync_vault_enabled: true,
                sync_mode: "webdav".into(),
                sync_webdav_url: dav_url.clone(),
                sync_webdav_username: "gamer".into(),
                sync_webdav_password: "token-xyz".into(),
                sync_device_id: "dev-a".into(),
                sync_device_name: "台式机A".into(),
                sync_patches_enabled: true,
                sync_patch_max_mb: 50,
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game_a = db::insert_manual_game(&db_a, "Winter", &game_a_dir.to_string_lossy(), vec![])
            .unwrap();
        db_a.execute(
            "UPDATE games SET steam_app_id = '2495450', sync_key = 'steam_2495450' WHERE id = ?1",
            rusqlite::params![game_a.id],
        )
        .unwrap();

        let mod_src = tmp.path().join("cn_mod");
        std::fs::create_dir_all(&mod_src).unwrap();
        std::fs::write(mod_src.join("patchme.dat"), b"CN_MODDED").unwrap();
        let patch_a = patch_engine::import_patch(
            &db_a,
            &repo_a,
            ImportPatchInput {
                game_id: game_a.id.clone(),
                source_path: mod_src.to_string_lossy().into_owned(),
                name: "CNPatch".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("patch".into()),
            },
        )
        .unwrap();
        patch_engine::enable_patch(&db_a, &repo_a, &patch_a.id, true).unwrap();

        custom_save::create_custom_snapshot(
            &db_a,
            &saves_a,
            &game_a.id,
            "A机进度",
            Some(vec![save_a_dir.to_string_lossy().into_owned()]),
        )
        .unwrap();

        let rep_a = sync_vault::sync_vault_now(&db_a, &settings_a, None, true).unwrap();
        assert_eq!(rep_a.pushed_saves, 1);
        assert_eq!(rep_a.pushed_patches, 1);

        // Device B pulls over WebDAV and applies
        let db_b = db::init_db(&tmp.path().join("b.db")).unwrap();
        let repo_b = tmp.path().join("repo_b");
        let saves_b = tmp.path().join("saves_b");
        let game_b_dir = tmp.path().join("B_Games").join("Winter");
        let save_b_dir = game_b_dir.join("www").join("save");
        std::fs::create_dir_all(game_b_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_b_dir).unwrap();
        std::fs::write(game_b_dir.join("patchme.dat"), b"ORIG_B").unwrap();

        let settings_b = db::update_settings(
            &db_b,
            &AppSettings {
                patch_repo_root: repo_b.to_string_lossy().into_owned(),
                save_backup_root: saves_b.to_string_lossy().into_owned(),
                sync_vault_enabled: true,
                sync_mode: "webdav".into(),
                sync_webdav_url: dav_url,
                sync_webdav_username: "gamer".into(),
                sync_webdav_password: "token-xyz".into(),
                sync_device_id: "dev-b".into(),
                sync_device_name: "掌机B".into(),
                sync_patches_enabled: true,
                sync_patch_max_mb: 50,
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game_b = db::insert_manual_game(&db_b, "Winter", &game_b_dir.to_string_lossy(), vec![])
            .unwrap();
        db_b.execute(
            "UPDATE games SET steam_app_id = '2495450', sync_key = 'steam_2495450' WHERE id = ?1",
            rusqlite::params![game_b.id],
        )
        .unwrap();

        let rep_b = sync_vault::sync_vault_now(&db_b, &settings_b, None, true).unwrap();
        assert_eq!(rep_b.pulled_saves, 1);
        assert_eq!(rep_b.pulled_patches, 1);
        let st = &rep_b.game_statuses[0];
        assert_eq!(st.remote_device_name.as_deref(), Some("台式机A"));
        assert!(st.newer_remote_save_snapshot_id.is_some());
        assert_eq!(st.patch_plan_diff_enable, 1);

        let apply_res = sync_vault::apply_remote_sync_plan(
            &db_b,
            &settings_b,
            &game_b.id,
            st.newer_remote_save_snapshot_id.as_deref(),
            true,
        )
        .unwrap();
        assert_eq!(apply_res.applied_save_files, 1);
        assert_eq!(apply_res.enabled_patches, 1);
        assert_eq!(
            std::fs::read(save_b_dir.join("file1.rpgsave")).unwrap(),
            b"DAV_SAVE_A"
        );
        assert_eq!(
            std::fs::read(game_b_dir.join("patchme.dat")).unwrap(),
            b"CN_MODDED"
        );
    }

    #[test]
    fn write_atomic_uses_move_and_ignores_parent_403() {
        let tmp = tempdir().unwrap();
        let dav_root = tmp.path().join("dav_root");
        std::fs::create_dir_all(&dav_root).unwrap();
        let srv = MockWebDavServer::start_with_options(
            dav_root.clone(),
            "user",
            "pass",
            true,
        );
        let tr = WebDavTransport::new(
            &format!("http://{}/dav/ModVaultSync", srv.addr),
            "user",
            "pass",
        )
        .unwrap();

        tr.test_connection().unwrap();
        assert!(dav_root.join("ModVaultSync").is_dir());

        tr.write_atomic("meta/device.json", br#"{"ok":1}"#).unwrap();
        assert!(srv.saw_move.load(Ordering::Relaxed));
        assert!(tr.exists("meta/device.json").unwrap());
        let listed = tr.list_dir("meta").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "device.json");
    }
}
