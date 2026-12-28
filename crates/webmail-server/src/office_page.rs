//! Server-rendered OnlyOffice host pages. Opening the editor in its own tab keeps the
//! Document Server script isolated from the Svelte app (and makes the same flow work for
//! the desktop app by opening the URL in the system browser).

use webmail_core::office::EditorSession;

pub fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn document_type_label(doc_type: &str) -> &'static str {
    match doc_type {
        "word" => "文件",
        "cell" => "試算表",
        "slide" => "簡報",
        _ => "文件",
    }
}

const BASE_STYLE: &str = r#"
  :root { color-scheme: light; --ink:#132019; --forest:#1E5B48; --ivory:#F6F3EC; --ember:#F26B3A; --sand:#E9E3D7; --muted:#6F766F; }
  * { box-sizing: border-box; }
  html, body { height: 100%; margin: 0; }
  body { font-family: "Manrope", "Segoe UI", "Microsoft JhengHei", "PingFang TC", system-ui, sans-serif; color: var(--ink); background: var(--ivory); }
  .bar { height: 58px; display: flex; align-items: center; gap: 14px; padding: 0 18px; background: #FFFDF8; border-bottom: 1px solid var(--sand); position: relative; z-index: 5; }
  .brand { display: flex; align-items: center; gap: 9px; font-weight: 750; letter-spacing: -0.02em; font-size: 15px; white-space: nowrap; }
  .mark { width: 26px; height: 26px; border-radius: 9px; background: var(--forest); display: grid; place-items: center; color: #FFFDF8; }
  .mark svg { width: 15px; height: 15px; }
  .divider { width: 1px; height: 22px; background: var(--sand); }
  .doc { min-width: 0; display: flex; align-items: center; gap: 10px; flex: 1; }
  .doc-name { font-size: 14px; font-weight: 650; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .badge { flex-shrink: 0; font-size: 11.5px; font-weight: 650; padding: 4px 10px; border-radius: 999px; background: #E6F0EA; color: var(--forest); }
  .badge.readonly { background: #F3EEE4; color: #7C7466; }
  .badge.type { background: #F3EEE4; color: #5E665F; }
  .status { font-size: 12px; color: var(--muted); white-space: nowrap; }
  .close { appearance: none; border: 1px solid var(--sand); background: #FFFDF8; color: var(--ink); font: inherit; font-size: 13px; font-weight: 650; padding: 8px 14px; border-radius: 10px; cursor: pointer; }
  .close:hover { border-color: #CFC6B5; background: #F8F5EE; }
  @media (max-width: 640px) { .status { display: none; } .brand span { display: none; } }
"#;

/// Full-page host for an OnlyOffice editing session.
pub fn editor_html(session: &EditorSession) -> String {
    let config_json = serde_json::to_string(&session.config)
        .unwrap_or_else(|_| "{}".to_string())
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let filename = escape_html(&session.filename);
    // Failure degradation: if Document Server never loads, the
    // attachment must still be reachable. The signed download URL
    // in the config points at the backend origin Document Server
    // uses (possibly an internal hostname); its path+query works
    // same-origin from this page, which the browser can reach.
    let download_path = session
        .config
        .get("document")
        .and_then(|d| d.get("url"))
        .and_then(|u| u.as_str())
        .and_then(|u| u.find("/api/office/download").map(|i| u[i..].to_string()))
        .unwrap_or_default();
    let download_btn = if download_path.is_empty() {
        String::new()
    } else {
        format!(
            r#"<a class="btn" href="{}" download>下載附件</a> "#,
            escape_html(&download_path)
        )
    };
    let api_url = format!("{}/web-apps/apps/api/documents/api.js", session.public_url);
    let api_url_js = serde_json::to_string(&api_url).unwrap_or_else(|_| "\"\"".to_string()).replace('<', "\\u003c");
    let type_label = document_type_label(&session.doc_type);
    let mode_badge = if session.can_edit {
        r#"<span class="badge">可編輯 · 自動儲存</span>"#
    } else {
        r#"<span class="badge readonly">唯讀檢視</span>"#
    };

    format!(
        r#"<!doctype html>
<html lang="zh-Hant">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{filename} · OnlyOffice · WebMailA</title>
<style>
{BASE_STYLE}
  body {{ display: flex; flex-direction: column; overflow: hidden; }}
  .stage {{ position: relative; flex: 1; min-height: 0; background: #F1EEE7; }}
  #office-editor {{ position: absolute; inset: 0; }}
  #office-editor > iframe {{ width: 100% !important; height: 100% !important; border: 0; }}
  .overlay {{ position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 16px; text-align: center; padding: 28px; background: radial-gradient(circle at 30% 20%, #FCF9F2, #EFE9DD); z-index: 2; transition: opacity .25s ease, visibility .25s ease; }}
  .overlay.hidden {{ opacity: 0; visibility: hidden; pointer-events: none; }}
  .spinner {{ width: 34px; height: 34px; border-radius: 50%; border: 3px solid #D9D1C2; border-top-color: var(--forest); animation: spin 0.8s linear infinite; }}
  @keyframes spin {{ to {{ transform: rotate(360deg); }} }}
  .overlay h2 {{ margin: 0; font-size: 18px; letter-spacing: -0.02em; }}
  .overlay p {{ margin: 0; max-width: 520px; color: var(--muted); font-size: 13.5px; line-height: 1.65; }}
  .failure {{ position: absolute; inset: 0; display: none; flex-direction: column; align-items: center; justify-content: center; padding: 32px; text-align: center; background: #F7F3EA; z-index: 3; }}
  .failure.show {{ display: flex; }}
  .failure .emoji {{ width: 52px; height: 52px; border-radius: 16px; background: #FBE6DC; color: var(--ember); display: grid; place-items: center; font-size: 24px; font-weight: 800; margin-bottom: 14px; }}
  .failure h1 {{ font-size: 22px; margin: 0 0 8px; letter-spacing: -0.02em; }}
  .failure p {{ max-width: 560px; margin: 0 0 18px; line-height: 1.7; color: #5A635C; font-size: 14px; }}
  .failure code {{ background: #EFE9DD; padding: 2px 6px; border-radius: 6px; font-family: "JetBrains Mono", ui-monospace, monospace; font-size: 12px; }}
  .failure a.btn {{ display: inline-block; text-decoration: none; background: var(--ink); color: #FFFDF8; padding: 10px 18px; border-radius: 11px; font-size: 13.5px; font-weight: 650; }}
  .hint {{ font-size: 12px; color: #8A8F88; }}
</style>
</head>
<body>
  <header class="bar">
    <div class="brand">
      <span class="mark" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="5" width="18" height="14" rx="3"/><path d="m4 7 8 6 8-6"/></svg>
      </span>
      <span>WebMailA</span>
    </div>
    <span class="divider"></span>
    <div class="doc">
      <span class="doc-name" title="{filename}">{filename}</span>
      <span class="badge type">{type_label}</span>
      {mode_badge}
    </div>
    <span class="status" id="status">OnlyOffice Document Server</span>
    <button class="close" type="button" onclick="window.close(); setTimeout(function(){{ if(!window.closed) history.back(); }}, 150);">關閉分頁</button>
  </header>
  <main class="stage">
    <div id="office-editor"></div>
    <div class="overlay" id="overlay">
      <div class="spinner" id="spinner" aria-hidden="true"></div>
      <h2>正在啟動 OnlyOffice 編輯器</h2>
      <p>正在向 Document Server 取得編輯器資源，第一次載入可能需要幾秒鐘。</p>
    </div>
    <div class="failure" id="failure" role="alert">
      <div class="emoji">!</div>
      <h1>無法載入 OnlyOffice 編輯器</h1>
      <p id="failure-message">瀏覽器無法連線到 Document Server。請確認 OnlyOffice 服務已啟動，且 <code>WEBMAIL_ONLYOFFICE_PUBLIC_URL</code> 是瀏覽器可存取的網址。</p>
      <p class="hint" id="failure-detail"></p>
      {download_btn}<a class="btn" href="javascript:window.close()">關閉分頁</a>
    </div>
  </main>
  <script>
    (function () {{
      var config = {config_json};
      var apiUrl = {api_url_js};
      var overlay = document.getElementById('overlay');
      var failure = document.getElementById('failure');
      var failureDetail = document.getElementById('failure-detail');
      var statusEl = document.getElementById('status');
      var failed = false;
      function fail(message) {{
        if (failed) return;
        failed = true;
        overlay.classList.add('hidden');
        failure.classList.add('show');
        if (message) failureDetail.textContent = message;
        statusEl.textContent = '連線失敗';
      }}
      window.__webmailOfficeFail = fail;
      var script = document.createElement('script');
      script.src = apiUrl;
      script.async = true;
      script.onload = function () {{
        try {{
          if (!window.DocsAPI || typeof window.DocsAPI.DocEditor !== 'function') {{
            throw new Error('api.js 已載入，但找不到 DocsAPI.DocEditor');
          }}
          overlay.classList.add('hidden');
          failure.classList.remove('show');
          failed = false;
          new window.DocsAPI.DocEditor('office-editor', config);
          statusEl.textContent = 'OnlyOffice · 已連線';
          window.__webmailOfficeReady = true;
        }} catch (err) {{
          fail(err && err.message ? err.message : String(err));
        }}
      }};
      script.onerror = function () {{
        fail('無法載入 ' + apiUrl);
      }};
      document.head.appendChild(script);
      setTimeout(function () {{
        if (!window.__webmailOfficeReady) fail('連線逾時：' + apiUrl);
      }}, 25000);
    }})();
  </script>
</body>
</html>"#
    )
}

/// Friendly page used when OnlyOffice is disabled or the attachment cannot be opened.
pub fn error_page(title: &str, message: &str, hint: Option<&str>, status_note: &str) -> String {
    let status_note = escape_html(status_note);
    let title = escape_html(title);
    let message = escape_html(message);
    let hint_html = hint
        .map(|h| format!(r#"<pre>{}</pre>"#, escape_html(h)))
        .unwrap_or_default();
    format!(
        r#"<!doctype html>
<html lang="zh-Hant">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{title} · WebMailA</title>
<style>
{BASE_STYLE}
  body {{ display: grid; place-items: center; padding: 28px; background: radial-gradient(circle at 20% 10%, #FCF9F2, #EFE9DD); }}
  .card {{ width: min(640px, 100%); background: #FFFDF8; border: 1px solid var(--sand); border-radius: 24px; padding: 34px; box-shadow: 0 24px 70px rgba(19, 32, 25, 0.12); }}
  .kicker {{ font-size: 11.5px; font-weight: 750; letter-spacing: .12em; color: var(--ember); text-transform: uppercase; margin-bottom: 10px; }}
  h1 {{ margin: 0 0 10px; font-size: 26px; letter-spacing: -0.03em; line-height: 1.2; }}
  p {{ margin: 0 0 14px; color: #56605A; line-height: 1.75; font-size: 14.5px; }}
  pre {{ margin: 16px 0 8px; padding: 16px; border-radius: 14px; background: #132019; color: #E9F0EA; font: 12.5px/1.7 "JetBrains Mono", ui-monospace, Consolas, monospace; overflow-x: auto; white-space: pre-wrap; word-break: break-word; }}
  .note {{ margin-top: 18px; padding-top: 16px; border-top: 1px solid var(--sand); color: #8A8F88; font-size: 12.5px; }}
  button {{ appearance: none; border: 0; background: var(--ink); color: #FFFDF8; font: inherit; font-size: 13.5px; font-weight: 650; padding: 10px 18px; border-radius: 11px; cursor: pointer; margin-top: 8px; }}
</style>
</head>
<body>
  <main class="card">
    <div class="kicker">OnlyOffice · WebMailA</div>
    <h1>{title}</h1>
    <p>{message}</p>
    {hint_html}
    <button type="button" onclick="window.close()">關閉分頁</button>
    <div class="note">{status_note}</div>
  </main>
</body>
</html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session() -> EditorSession {
        EditorSession {
            config: json!({
                "document": {
                    "fileType": "xlsx",
                    "key": "k1",
                    "title": "報告.xlsx",
                    "url": "http://webmaila-internal:8080/api/office/download?token=abc.def"
                }
            }),
            doc_key: "k1".into(),
            can_edit: true,
            file_type: "xlsx".into(),
            doc_type: "cell".into(),
            filename: "報告.xlsx".into(),
            public_url: "http://localhost:8082".into(),
        }
    }

    #[test]
    fn failure_overlay_offers_same_origin_download() {
        // Document Server down must not strand the attachment: the
        // failure page links the signed download by path (the
        // config URL's internal hostname is unreachable here).
        let html = editor_html(&session());
        assert!(html.contains(r#"href="/api/office/download?token=abc.def""#), "{html}");
        assert!(html.contains("下載附件"));
        // A late load after the timeout dismisses the failure UI.
        assert!(html.contains("failure.classList.remove('show')"));
    }

    #[test]
    fn error_page_escapes_status_note() {
        let html = error_page("t", "m", None, "<script>alert(1)</script>");
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;"));
    }
}
