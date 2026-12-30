//! Rich demo mailbox used on first launch. Every message is stored as a real Markdown
//! file; attachments reference embedded, valid Office / PDF sample documents.

use crate::markdown::make_snippet;
use crate::media::render_media;
use crate::model::*;
use chrono::{DateTime, Duration, Utc};

pub struct PendingFile {
    pub rel_path: String,
    pub bytes: Vec<u8>,
}

pub struct SeedOutput {
    pub emails: Vec<Email>,
    pub files: Vec<PendingFile>,
}

const DOCX_MIME: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const XLSX_MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const PPTX_MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";

// ---------------------------------------------------------------------------
// Contacts
// ---------------------------------------------------------------------------
fn contact(name: &str, email: &str) -> Contact {
    Contact::new(name, email)
}
fn me() -> Contact {
    contact(ACCOUNT_NAME, ACCOUNT_EMAIL)
}
fn maya() -> Contact {
    contact("Maya Chen", "maya@northstar.studio")
}
fn hana() -> Contact {
    contact("Hana Sato", "hana@northstar.studio")
}
fn lucas() -> Contact {
    contact("Lucas Ferreira", "lucas@northstar.studio")
}
fn priya() -> Contact {
    contact("Priya Nair", "priya@northstar.studio")
}
fn daniel() -> Contact {
    contact("Daniel Wu", "daniel.wu@lumenbank.co")
}
fn sofia() -> Contact {
    contact("Sofia Almeida", "sofia@orbitmarket.io")
}
fn kenji() -> Contact {
    contact("Kenji Tanaka", "kenji@hikari-travel.jp")
}
fn nora() -> Contact {
    contact("Nora Lindqvist", "nora@fieldnotes.weekly")
}
fn ethan() -> Contact {
    contact("Ethan Park", "ethan@atlascloud.dev")
}
fn atlas() -> Contact {
    contact("Atlas Cloud", "notifications@atlascloud.dev")
}
fn camille() -> Contact {
    contact("Camille Laurent", "camille@formandfunction.fr")
}
fn mateo() -> Contact {
    contact("Mateo Ruiz", "mateo@kumo-coffee.com")
}
fn kumo() -> Contact {
    contact("Kumo Coffee", "hello@kumo-coffee.com")
}
fn finn() -> Contact {
    contact("Finn O'Connor", "finn@harborworks.io")
}
fn jonas() -> Contact {
    contact("Jonas Weber", "jonas@northlight.studio")
}
fn mei() -> Contact {
    contact("Mei Tanaka", "mei@paperlantern.jp")
}
fn pulse() -> Contact {
    contact("Pulse Studio", "events@pulse.studio")
}
fn northstar_finance() -> Contact {
    contact("Northstar Finance", "finance@northstar.studio")
}
fn northstar_people() -> Contact {
    contact("Northstar People", "people@northstar.studio")
}
fn northstar_studio() -> Contact {
    contact("Northstar Studio", "studio@northstar.studio")
}
fn orbit() -> Contact {
    contact("Orbit Market", "orders@orbitmarket.io")
}
fn fieldnotes() -> Contact {
    contact("Fieldnotes Weekly", "hello@fieldnotes.weekly")
}
fn lumen() -> Contact {
    contact("Lumen Bank", "statements@lumenbank.co")
}
fn grace() -> Contact {
    contact("Grace Liu", "grace@lumenbank.co")
}
fn hikari() -> Contact {
    contact("Hikari Travel", "booking@hikari-travel.jp")
}
fn form() -> Contact {
    contact("Form & Function", "dispatch@formandfunction.fr")
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------
struct SeedEmail {
    id: String,
    thread: String,
    folder: &'static str,
    from: Contact,
    to: Vec<Contact>,
    cc: Vec<Contact>,
    subject: String,
    date: DateTime<Utc>,
    read: bool,
    starred: bool,
    important: bool,
    labels: Vec<&'static str>,
    category: &'static str,
    cover: Option<&'static str>,
    assets: Vec<&'static str>,
    body: String,
    snippet: Option<String>,
}

impl SeedEmail {
    fn new(id: &str, thread: &str, from: Contact, subject: &str, date: DateTime<Utc>, body: &str) -> Self {
        Self {
            id: id.to_string(),
            thread: thread.to_string(),
            folder: "inbox",
            from,
            to: vec![me()],
            cc: vec![],
            subject: subject.to_string(),
            date,
            read: true,
            starred: false,
            important: false,
            labels: vec![],
            category: "primary",
            cover: None,
            assets: vec![],
            body: body.to_string(),
            snippet: None,
        }
    }
    fn folder(mut self, folder: &'static str) -> Self {
        self.folder = folder;
        self
    }
    fn to(mut self, to: Vec<Contact>) -> Self {
        self.to = to;
        self
    }
    fn unread(mut self) -> Self {
        self.read = false;
        self
    }
    fn star(mut self) -> Self {
        self.starred = true;
        self
    }
    fn imp(mut self) -> Self {
        self.important = true;
        self
    }
    fn tag(mut self, labels: &[&'static str]) -> Self {
        self.labels = labels.to_vec();
        self
    }
    fn cat(mut self, category: &'static str) -> Self {
        self.category = category;
        self
    }
    fn cover(mut self, cover: &'static str) -> Self {
        self.cover = Some(cover);
        self
    }
    fn attach(mut self, assets: &[&'static str]) -> Self {
        self.assets = assets.to_vec();
        self
    }
    fn snippet(mut self, snippet: &str) -> Self {
        self.snippet = Some(snippet.to_string());
        self
    }
}

struct SeedCtx {
    emails: Vec<Email>,
    files: Vec<PendingFile>,
}

impl SeedCtx {
    fn add(&mut self, spec: SeedEmail) {
        let mut attachments = Vec::new();
        for (idx, key) in spec.assets.iter().enumerate() {
            let (display, mime, kind, office, bytes) = asset_parts(key);
            let ext = display.rsplit_once('.').map(|(_, e)| e).unwrap_or("bin").to_ascii_lowercase();
            let att_id = format!("att-{}-{}", spec.id.trim_start_matches("m-"), idx + 1);
            let rel_path = format!("attachments/{}/{}.{}", spec.id, att_id, ext);
            self.files.push(PendingFile { rel_path, bytes });
            let size = self.files.last().map(|f| f.bytes.len() as u64).unwrap_or(0);
            attachments.push(Attachment {
                id: att_id,
                name: display.to_string(),
                mime: mime.to_string(),
                size,
                kind: kind.to_string(),
                office,
                content_id: None,
            });
        }
        let snippet = spec.snippet.unwrap_or_else(|| {
            if spec.body.trim().is_empty() {
                "尚未填寫內容".to_string()
            } else {
                make_snippet(&spec.body)
            }
        });
        self.emails.push(Email {
            id: spec.id.to_string(),
            thread_id: spec.thread.to_string(),
            folder: spec.folder.to_string(),
            from: spec.from,
            from_all: vec![],
            reply_to: vec![],
            to: spec.to,
            cc: spec.cc,
            bcc: vec![],
            subject: spec.subject,
            snippet,
            date: spec.date,
            date_suspect: false,
            read: spec.read,
            starred: spec.starred,
            important: spec.important,
            labels: spec.labels.into_iter().map(|l| l.to_string()).collect(),
            attachments,
            category: spec.category.to_string(),
            cover: spec.cover.map(|c| c.to_string()),
            message_id: None,
            imap_uid: None,
            uid_validity: None,
            imap_folder: None,
            imap_locations: vec![],
            account_key: None,
            remote_deleted: false,
            raw_sha256: None,
            raw_size: None,
            calendar: None,
            auth: None,
            body_md: spec.body,
            has_html: false,
            body_loaded: true,
        });
    }
}

fn asset_parts(key: &str) -> (&'static str, &'static str, &'static str, bool, Vec<u8>) {
    match key {
        "deck" => (
            "Q4_設計回顧.pptx",
            PPTX_MIME,
            "slide",
            true,
            include_bytes!("../assets/samples/q4_design_review.pptx").to_vec(),
        ),
        "brand_doc" => (
            "品牌規範_v3.docx",
            DOCX_MIME,
            "doc",
            true,
            include_bytes!("../assets/samples/brand_guidelines_v3.docx").to_vec(),
        ),
        "brief" => (
            "產品需求文件_v2.docx",
            DOCX_MIME,
            "doc",
            true,
            include_bytes!("../assets/samples/product_brief_v2.docx").to_vec(),
        ),
        "expenses" => (
            "11月費用明細.xlsx",
            XLSX_MIME,
            "sheet",
            true,
            include_bytes!("../assets/samples/november_expenses.xlsx").to_vec(),
        ),
        "budget" => (
            "行銷預算_2027.xlsx",
            XLSX_MIME,
            "sheet",
            true,
            include_bytes!("../assets/samples/marketing_budget_2027.xlsx").to_vec(),
        ),
        "pdf_kyoto" => (
            "京都五日行程.pdf",
            "application/pdf",
            "pdf",
            false,
            include_bytes!("../assets/samples/kyoto_itinerary.pdf").to_vec(),
        ),
        "sprint_notes" => (
            "sprint_notes.md",
            "text/markdown; charset=utf-8",
            "text",
            false,
            include_bytes!("../assets/samples/sprint_notes.md").to_vec(),
        ),
        "tokens" => (
            "brand_tokens.csv",
            "text/csv; charset=utf-8",
            "csv",
            false,
            include_bytes!("../assets/samples/brand_tokens.csv").to_vec(),
        ),
        "press_kit" => (
            "press_kit.txt",
            "text/plain; charset=utf-8",
            "text",
            false,
            include_bytes!("../assets/samples/press_kit.txt").to_vec(),
        ),
        "moodboard" => (
            "brand_moodboard.svg",
            "image/svg+xml",
            "image",
            false,
            render_media("brand", Some(1200), Some(760)).into_bytes(),
        ),
        "kyoto_map" => (
            "kyoto_map.svg",
            "image/svg+xml",
            "image",
            false,
            render_media("map", Some(1200), Some(760)).into_bytes(),
        ),
        _ => ("attachment.bin", "application/octet-stream", "other", false, Vec::new()),
    }
}

fn ago(now: DateTime<Utc>, days: i64, hours: i64, minutes: i64) -> DateTime<Utc> {
    now - Duration::days(days) - Duration::hours(hours) - Duration::minutes(minutes)
}

fn team() -> Vec<Contact> {
    vec![maya(), hana(), lucas(), priya()]
}

// ---------------------------------------------------------------------------
// Seed entry
// ---------------------------------------------------------------------------
pub fn build_seed(now: DateTime<Utc>) -> SeedOutput {
    let mut ctx = SeedCtx { emails: Vec::new(), files: Vec::new() };

    // ---------------- Inbox · featured threads ----------------
    ctx.add(
        SeedEmail::new(
            "m-q4-1",
            "t-q4-review",
            maya(),
            "Q4 設計衝刺回顧與下一步（初稿）",
            ago(now, 2, 4, 10),
            r#"Hi Alex，

先把明天討論用的初稿寄給你。目前投影片有 4 頁，最後一頁「下一步」還想聽聽你的意見。

這季最明顯的變化是，設計系統終於從「建議」變成「預設」：Checkout v3 的每一個畫面都直接從共用元件開始，工程端也不再需要手動對色。

明天我會再補上完整的數據與面談摘要，先請你幫我留 30 分鐘看一下方向就好。

Maya"#,
        )
        .tag(&["work", "design"])
        .cover("brand"),
    );
    ctx.add(
        SeedEmail::new(
            "m-q4-2",
            "t-q4-review",
            maya(),
            "Q4 設計衝刺回顧與下一步",
            ago(now, 0, 1, 12),
            r#"Hi Alex，

Q4 的設計衝刺告一段落，我把成果整理成一份簡報，想先讓你看過，週四的檢視會議一起討論。

![Q4 設計衝刺回顧](/api/media/brand?w=1200)

## 這一季的三個關鍵成果

- **設計系統採用率 87%**：較 Q3 提升 23 個百分點，Checkout v3 已全面改用共用元件。
- **首次交付週期縮短 38%**：從需求確認到可測試版本，中位數由 21 天降為 13 天。
- **客戶滿意度 4.8 / 5**：來自 14 場上市後訪談與 126 份問卷。

> 最值得保留的作法，是我們把「設計決策」寫進每次 sprint 的共筆，而不是留在聊天室裡。

## 需要你幫忙確認的事

1. 週四 10:00 的檢視會議是否可以由你開場？（約 10 分鐘，談 2027 的優先順序）
2. 簡報第 4 頁的下一步，是否需要加入工程端的產能評估？
3. 附件中的 sprint 筆記可以直接分享給新加入的同事嗎？

完整簡報與筆記都在附件，回覆這封信或直接敲我都可以。

Best,
Maya

---

**Maya Chen** · Design & Product Lead  
Northstar Studio · maya@northstar.studio"#,
        )
        .unread()
        .star()
        .imp()
        .tag(&["work", "design"])
        .cover("brand")
        .attach(&["deck", "sprint_notes"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-deploy-1",
            "t-deploy",
            lucas(),
            "PR #482：部署流程自動化",
            ago(now, 2, 3, 20),
            r#"Alex，

我把部署流程整理成一個 PR，想請你有空時幫忙看一下架構有沒有問題。重點是 release job 的觸發條件，以及 canary 失敗時的 rollback 路徑。

PR 連結在共用雲端的 `atlas-web/pull/482`，跑完 CI 大約 11 分鐘。

Lucas"#,
        )
        .tag(&["work"])
        .cover("product"),
    );
    ctx.add(
        SeedEmail::new(
            "m-deploy-2",
            "t-deploy",
            me(),
            "Re: PR #482：部署流程自動化",
            ago(now, 1, 5, 0),
            r#"Lucas，

我下午會看。初步掃過 YAML，想確認兩件事：

1. canary 的錯誤率是看 5xx 還是全部錯誤？
2. rollback 後會不會自動通知 on-call？

其他看起來方向沒問題。

Alex"#,
        )
        .folder("sent")
        .to(vec![lucas()])
        .tag(&["work"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-deploy-3",
            "t-deploy",
            lucas(),
            "Re: PR #482：部署流程自動化 — 補上 benchmark",
            ago(now, 0, 2, 40),
            r#"Alex，

謝謝你昨天先看過一輪，我補上 CI benchmark 與 rollback 的步驟。

## 這次改了什麼

- 把 `deploy.yml` 拆成 build / test / release 三個 job，release 只在 `main` 觸發
- 新增 canary 階段：前 10% 流量觀察 5 分鐘，錯誤率（5xx + timeout）超過 1% 自動 rollback
- 快取 `~/.cargo` 與 `node_modules`，平均部署時間從 8 分 42 秒降到 4 分 18 秒

```yaml
release:
  needs: [build, test]
  if: github.ref == 'refs/heads/main'
  environment: production
  steps:
    - uses: ./.github/actions/deploy
      with:
        strategy: canary
```

Rollback 只需要在 Actions 頁面重跑上一個成功的 release；我也在 rollback 結束時加上 on-call 通知，文件補在 `docs/deploy.md`。

方便的話今天下班前幫我 approve，我想趕在週四前合併。

Lucas"#,
        )
        .unread()
        .tag(&["work"])
        .cover("product"),
    );

    ctx.add(
        SeedEmail::new(
            "m-brand-1",
            "t-brand-refresh",
            hana(),
            "Brand refresh — 最終方向確認",
            ago(now, 0, 5, 20),
            r#"嗨 Alex，

品牌重塑走到最後一輪了。上週三場工作坊之後，我們把方向收斂成「**沉穩的森林綠 + 溫暖的象牙紙色 + 只用於關鍵行動的柿橙**」。想請你確認這個方向，我好安排下週的資產產出。

![品牌色彩與幾何系統](/api/media/design?w=1200)

## 為什麼是這三個顏色

- **Forest `#1E5B48`**：取代舊版的亮藍，讓產品在商務語境裡更沉穩，也與京都據點的木質調性呼應。
- **Ivory `#F6F3EC`**：降低長篇閱讀的對比壓力，比純白更耐看。
- **Ember `#F26B3A`**：只保留給「未讀、需要行動、關鍵 CTA」，不再作為一般裝飾。

| Token | 色值 | 使用比例 |
| --- | --- | --- |
| Ink | `#132019` | 40% |
| Forest | `#1E5B48` | 25% |
| Ivory | `#F6F3EC` | 25% |
| Ember | `#F26B3A` | 8% |
| Sand | `#E9E3D7` | 2% |

> 我們的目標不是讓品牌「更搶眼」，而是讓每一次出現都更值得被記住。

附件是最新的品牌規範 v3 與 token 表。若方向沒問題，我週五前會把簡報母版與社群模板一起放到共用雲端。

Hana  
Brand Design Director · Northstar Studio"#,
        )
        .unread()
        .star()
        .imp()
        .tag(&["design", "work"])
        .cover("design")
        .attach(&["brand_doc", "tokens"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-brand-2",
            "t-brand-refresh",
            me(),
            "Re: Brand refresh — 最終方向確認",
            ago(now, 0, 3, 30),
            r#"Hana，

方向我同意，特別是「柿橙只留給需要行動的提示」這一點，對產品介面的層級幫助很大。

兩個小建議：

1. 簡報母版可以把章節數字再放大一點，遠距觀看會更清楚。
2. 規範裡的行動版 icon 最小尺寸，請加註 20px 與 24px 的差異。

其他照這個方向推進即可，辛苦了！

Alex"#,
        )
        .folder("sent")
        .to(vec![hana()])
        .tag(&["design", "work"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-expenses-1",
            "t-expenses",
            priya(),
            "11 月費用明細（已核對）",
            ago(now, 0, 8, 15),
            r#"Alex 好，

11 月的費用明細核對完成了，總計 **NT$ 146,350**，比我原先預估的低約 6%。主要差異是雲端運算費用在月底調降了規格。

## 需要你留意的地方

- 硬體（27 吋螢幕 ×2）走的是匯款，發票已由行政代收。
- 攝影拍攝費用在 11/21 入帳，屬於 2027 品牌專案的預付費用，會計師說可以認列在明年 Q1。
- 交通與餐飲的單據都齊全，沒有缺漏。

明細在附件，請你確認後回覆我一聲，我就送簽核。

Priya  
Finance Operations · Northstar Studio"#,
        )
        .tag(&["finance"])
        .cover("chart")
        .attach(&["expenses"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-expenses-2",
            "t-expenses",
            me(),
            "Re: 11 月費用明細（已核對）",
            ago(now, 0, 6, 30),
            r#"Priya，

收到，數字和我這邊的紀錄一致。硬體與攝影兩筆沒有問題，可以送簽核。

另外想確認，12 月的雲端費用是否會反映新的企業方案？如果會，明年 Q1 的預算表我再一起更新。

謝謝，
Alex"#,
        )
        .folder("sent")
        .to(vec![priya()])
        .tag(&["finance"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-kyoto-1",
            "t-kyoto",
            kenji(),
            "京都五日行程與電子票券",
            ago(now, 1, 2, 5),
            r#"Alex 先生 您好，

感謝您透過 Hikari Travel 預訂「京都五日慢旅」。您的行程與電子票券已經確認，附件包含完整行程 PDF 與手繪風格地圖。

![京都街區散步地圖](/api/media/kyoto?w=1200)

## 行程亮點

- **12/28 抵達**：HARUKA 特急直達京都站，入住祇園町家旅館「白川」。
- **12/29 嵐山**：清晨 7:30 出發，避開竹林人潮；午餐為湯豆腐「松正」。
- **12/31 跨年**：伏見稻荷千本鳥居 → 知恩院除夕鐘聲 → 旅館跨年蕎麥麵。
- **01/01 初詣**：下鴨神社，14:20 關西機場起飛返台。

> 冬季京都早晚氣溫約 0–7°C，建議攜帶保暖外套與好走的鞋。12/31 傍晚的人潮較多，我們已為您預留計程車接送。

## 需要您回覆的事項

1. 12/29 午餐是否有飲食限制？（素食 / 甲殼類過敏等）
2. 是否需要加購 12/30 的大德寺茶席？（每人 ¥3,800）

回覆這封信即可，我們會在 24 小時內為您處理。

Hikari Travel  
Kenji Tanaka · 台北 / 京都  
+886 2 5550 0188"#,
        )
        .unread()
        .star()
        .tag(&["travel"])
        .cover("kyoto")
        .attach(&["pdf_kyoto", "kyoto_map"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-kyoto-2",
            "t-kyoto",
            me(),
            "Re: 京都五日行程與電子票券",
            ago(now, 0, 20, 0),
            r#"Kenji 先生 您好，

行程看起來很棒，謝謝您幫我們安排在跨年夜從知恩院步行回旅館的路線。

兩位都沒有飲食限制；大德寺茶席請幫我們加購兩位。另外想確認 12/31 晚餐是否還有「鴨川畔的跨年夜晚餐」名額？若已額滿也沒關係。

期待月底的旅行！

Alex Lin"#,
        )
        .folder("sent")
        .to(vec![kenji()])
        .tag(&["travel"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-fieldnotes-148",
            "t-fieldnotes-148",
            nora(),
            "Fieldnotes #148 · The art of paying attention",
            ago(now, 1, 5, 0),
            r#"**Fieldnotes Weekly** · Issue #148 · 5 min read

![清晨的書桌](/api/media/paper?w=1200)

## 本期主題：專注，是一種減法

我們總以為注意力只和意志力有關，但這週和研究者的訪談讓我改變了想法：**注意力其實是環境的產物**。與其每天責怪自己分心，不如重新設計那張書桌、那個早上、那些通知。

> 「你不需要更努力地專注，你只需要讓分心變得更困難。」—— 受訪者，認知心理學家

### 這週值得一看

1. **為什麼日曆不該塞滿**：把會議之間留 25 分鐘，不是浪費，而是讓思考有地方落地。
2. **一張好桌子的三個條件**：足夠的深度、柔和的光、一個看不到手機的角落。
3. **冬日散步歌單**：42 分鐘，沒有歌詞，適合走路時什麼都不想。

### 編者的話

這封信是在早上六點寫的。天色還沒亮，咖啡剛好，沒有開任何通知。如果只能給你一個建議，那就是：**把最重要的那一件事，放到一天裡最安靜的時段。**

下週見，  
Nora

---

你收到這封信是因為訂閱了 Fieldnotes Weekly。  
[閱讀線上版](#) · [管理訂閱偏好](#) · [退訂](#)"#,
        )
        .unread()
        .cat("updates")
        .tag(&["updates"])
        .cover("paper"),
    );

    ctx.add(
        SeedEmail::new(
            "m-atlas-bill",
            "t-atlas-bill",
            ethan(),
            "12 月帳單與用量摘要",
            ago(now, 2, 1, 10),
            r#"Hi Alex，

這是 Northstar Studio 12 月的 Atlas Cloud 用量摘要，本期帳單為 **US$ 612.40**（約 NT$ 19,840），比上月下降 8%。

| 服務 | 用量 | 金額 |
| --- | --- | --- |
| Compute (c7g.large ×3) | 2,160 小時 | $388.80 |
| Object Storage | 4.2 TB | $96.20 |
| Managed Postgres | 1 叢集 | $124.00 |
| Egress | 1.8 TB | $3.40 |

用量下降主要是因為我們把 nightly build 的執行時間從 35 分鐘縮短到 18 分鐘。付款方式維持企業卡，扣款日為 1 月 5 日。

Ethan Park  
Account Manager · Atlas Cloud"#,
        )
        .cat("updates")
        .tag(&["finance", "updates"])
        .cover("chart"),
    );

    ctx.add(
        SeedEmail::new(
            "m-orbit-1",
            "t-orbit-order",
            sofia(),
            "您的訂單已出貨：北歐陶杯組",
            ago(now, 4, 2, 0),
            r#"Alex 您好，

您訂購的「北歐陶杯組（燕麥白 ×2）」已於今天上午出貨，預計 2–3 個工作天送達。包裹編號：ORB-7712-4821。

Sofia  
Orbit Market 客戶服務"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("coffee"),
    );
    ctx.add(
        SeedEmail::new(
            "m-orbit-2",
            "t-orbit-order",
            sofia(),
            "您的訂單已送達：北歐陶杯組",
            ago(now, 2, 6, 0),
            r#"Alex 您好，

您的「北歐陶杯組（燕麥白 ×2）」已送達，簽收人：管理室。希望它們能為你的早晨咖啡帶來一點北歐的安靜。

![北歐陶杯靈感](/api/media/coffee?w=1200)

## 保養小提醒

- 可使用洗碗機，但建議上層清洗以維持釉面光澤。
- 第一次使用前，以溫水沖洗即可，不需浸泡。
- 若對商品有任何問題，直接在信中回覆即可，我們會在一個工作天內處理。

邀請你為這次的購物體驗留下評價，也歡迎看看我們本週的冬季選物。

Sofia  
Orbit Market · Customer Care"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("coffee"),
    );

    ctx.add(
        SeedEmail::new(
            "m-lumen-q4",
            "t-lumen-q4",
            daniel(),
            "投資組合季度回顧：2026 Q4",
            ago(now, 3, 2, 0),
            r#"Alex 你好，

第四季的市場波動比預期大，但你的投資組合在股債配置得宜下，單季報酬為 **+5.8%**，略高於基準指數的 +4.9%。以下是重點整理。

![季度資產走勢](/api/media/chart?w=1200)

## 資產配置

| 類別 | 目前比重 | 季變動 |
| --- | --- | --- |
| 全球股票 ETF | 54% | +2% |
| 投資級債券 | 28% | -1% |
| 現金與短期票券 | 12% | -1% |
| 另類資產 | 6% | 0% |

## 顧問觀點

1. **再平衡**：股票比重已略高於目標區間，建議在 1 月中將 2% 轉入債券。
2. **稅務**：年底前可實現約 NT$ 48,000 的資本利得，仍在你今年的免稅額度內。
3. **緊急預備金**：目前約 5.2 個月支出，維持不變即可。

> 以上為一般性資訊分享，不構成個別投資建議。實際決策請依你的整體財務規劃調整。

如果想預約 20 分鐘的年度檢視，直接回覆這封信，我會安排時間。

Daniel Wu  
Wealth Advisor · Lumen Bank"#,
        )
        .unread()
        .tag(&["finance"])
        .cover("chart"),
    );

    ctx.add(
        SeedEmail::new(
            "m-form-62",
            "t-form-62",
            camille(),
            "Dispatch 62 — 冬季選物與工作室拜訪",
            ago(now, 3, 6, 0),
            r#"**FORM & FUNCTION · DISPATCH 62**

![冬日工作室一角](/api/media/interior?w=1200)

## 冬季選物：讓空間慢下來

這個冬天，我們拜訪了三位把「慢」放進作品裡的創作者：一位做陶、一位做燈、一位把舊木窗改造成椅子。他們的共同點是——不急著讓作品看起來很新。

> 「好的器物不是讓你第一眼驚呼，而是三年後你還在用，而且它變得更好看。」

## 本週三件事

- **工作室拜訪**：里昂近郊的 Atelier Mira，預約制，週四至週六開放。
- **材質筆記**：亞麻、白蠟木與未上釉陶土，是今年冬天最常出現的組合。
- **播放清單**：六首適合午后整理空間的曲子，長度 31 分鐘。

下封見，  
Camille

---

Form & Function · 每兩週一封，關於器物、空間與生活的方式。  
[退訂](#) · [偏好設定](#)"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("interior"),
    );

    ctx.add(
        SeedEmail::new(
            "m-kumo-1",
            "t-kumo-new-beans",
            mateo(),
            "新豆到貨：衣索比亞 Bensa",
            ago(now, 4, 3, 0),
            r#"嗨 Alex，

今年的新產季第一批「衣索比亞 Bensa」到了！我們上週六試烘了三個批次，最後選定淺中焙，風味是**白桃、佛手柑與一點伯爵茶尾韻**。

![手沖咖啡時光](/api/media/coffee?w=1200)

## 沖煮建議

- 粉水比：1 : 16（15g 粉對 240ml 水）
- 水溫：92°C
- 研磨：中細，接近二砂粗細
- 分段：悶蒸 30 秒 → 兩段注水，總時間約 2 分 20 秒

第一批只有 40 包，會員優先預購到週五。回覆這封信說「我要」即可，我們會幫你保留兩包，週末店取或低溫配送都可以。

Mateo  
Roaster · Kumo Coffee"#,
        )
        .unread()
        .cat("updates")
        .tag(&["updates"])
        .cover("coffee"),
    );

    ctx.add(
        SeedEmail::new(
            "m-harbor-1",
            "t-harbor-renovation",
            finn(),
            "倉庫翻新報價與時程",
            ago(now, 4, 8, 0),
            r#"Alex，

倉庫翻新的報價出來了，總工程期約 7 週（1/12 – 2/27），可以趕在 3 月的快閃活動前完工。

## 報價摘要

| 項目 | 金額 (TWD) |
| --- | --- |
| 水電與照明重拉 | 218,000 |
| 地坪整理與耐磨漆 | 146,000 |
| 隔間與收納系統 | 182,000 |
| 空調與通風 | 134,000 |
| 監工與雜項 | 40,000 |
| **合計** | **720,000** |

## 時程關鍵

1. **第 1–2 週**：拆除與水電，期間不需團隊進場。
2. **第 3–5 週**：地坪與隔間，假日可施工以減少影響。
3. **第 6–7 週**：空調、驗收與細清。

我會在 12/22 前保留這個報價。如果確認，我們可以先排 1 月的工班。

Finn O'Connor  
Project Lead · Harbor Works"#,
        )
        .tag(&["work", "finance"])
        .cover("studio"),
    );

    ctx.add(
        SeedEmail::new(
            "m-northlight-1",
            "t-northlight",
            jonas(),
            "合作提案：2027 春季攝影",
            ago(now, 5, 2, 0),
            r#"Hi Alex，

上次在京都的設計交流會聊得很愉快。想正式提案，邀請 Northstar Studio 與我們一起完成 2027 春季的形象攝影。

![海岸線攝影概念](/api/media/coast?w=1200)

## 提案概念：「Between Tides」

我們想拍的不是產品，而是「等待與抵達之間」的那段時間：清晨的海岸、還沒開門的咖啡店、折好的外套。預計 3 天拍攝，地點在花蓮與東北角。

- **時間**：2027 年 3 月 8–10 日（遇雨順延至 3/15–17）
- **交付**：主視覺 12 張、社群短版 24 張、幕後側拍 1 支
- **預算**：NT$ 480,000（含造型、場地與後期調色）

如果你們有興趣，我想約下週二或週三下午聊聊細節。

Jonas Weber  
Creative Director · Northlight Studio"#,
        )
        .unread()
        .tag(&["work", "design"])
        .cover("coast"),
    );
    ctx.add(
        SeedEmail::new(
            "m-northlight-2",
            "t-northlight",
            me(),
            "Re: 合作提案：2027 春季攝影",
            ago(now, 4, 0, 30),
            r#"Hi Jonas，

「Between Tides」的概念我們都很喜歡，尤其是把重點放在「等待與抵達之間」，和明年春季的產品節奏很合。

下週二下午 3 點可以，我們線上聊 45 分鐘。想先請你準備：

1. 兩位攝影師過往的海岸作品各 3 張
2. 造型與場地的初步人選
3. 如果遇到連續雨天，備用場地的想法

期待聊聊！

Alex"#,
        )
        .folder("sent")
        .to(vec![jonas()])
        .tag(&["work", "design"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-paperlantern-1",
            "t-paperlantern",
            mei(),
            "工作坊場地確認：紙燈籠工房",
            ago(now, 5, 7, 0),
            r#"Alex 您好，

您預約的「和紙燈籠製作工作坊」已確認：**1 月 3 日（日）14:00–16:30**，地點在紙燈籠工房二樓（京都市東山區）。講師為第三代職人田中老師，全程以日文進行，現場提供中文協助。

![紙燈籠工房庭園](/api/media/garden?w=1200)

## 當天流程

1. 14:00 工房介紹與材料說明
2. 14:20 骨架組立
3. 15:00 貼紙與構圖
4. 16:00 乾燥與包裝

費用已包含材料與茶點，作品會於當天帶回。工作室內有貓，若同行者對貓毛過敏請提前告知。

期待與您見面。

Mei Tanaka  
Paper Lantern Atelier"#,
        )
        .tag(&["travel", "work"])
        .cover("garden"),
    );

    ctx.add(
        SeedEmail::new(
            "m-pulse-invite",
            "t-pulse-invite",
            pulse(),
            "邀請：年終設計交流夜 12/27",
            ago(now, 1, 8, 0),
            r#"Hi 設計同好，

一年一度的 **Pulse 年終設計交流夜** 將在 12 月 27 日（六）19:00 於台北「光點藝廊」舉行。今年主題是「**Slow Interfaces**」——談那些不追求即時回饋、卻讓人願意停留的介面。

![夜色中的交流夜會場](/api/media/night?w=1200)

## 當晚流程

- **19:00** 入場與交流
- **19:40** 三場閃電講（每場 8 分鐘）
- **20:30** 圓桌對談：設計師與工程師如何一起慢下來
- **21:20** 自由交流與小食

現場備有熱紅酒與無酒精飲品。名額有限，回覆這封信即可保留席位，我們會再寄送電子票。

Pulse Studio  
events@pulse.studio"#,
        )
        .unread()
        .tag(&["design"])
        .cover("night")
        .snippet("一年一度的 Pulse 年終設計交流夜將在 12 月 27 日 19:00 於光點藝廊舉行，今年主題是「Slow Interfaces」。"),
    );

    ctx.add(
        SeedEmail::new(
            "m-finance-reminder",
            "t-finance-reminder",
            northstar_finance(),
            "提醒：12/20 前提交本月單據",
            ago(now, 0, 7, 0),
            r#"各位同仁好，

提醒大家，12 月的費用單據請於 **12 月 20 日（日）23:59 前** 提交至財務系統，以利年末結帳。

## 需要注意

- 12/21 之後收到的單據將列入 2027 年 1 月帳期。
- 發票買受人請填寫「北極星設計有限公司」，統編 9055-0188。
- 超過 NT$ 3,000 的餐飲費請附上與會名單。
- 若單據遺失，請填寫遺失證明並由主管簽核。

如果有任何疑問，回覆這封信或直接找 Priya。

Northstar Finance"#,
        )
        .unread()
        .tag(&["finance", "work"])
        .snippet("12 月的費用單據請於 12 月 20 日 23:59 前提交至財務系統，以利年末結帳。"),
    );

    ctx.add(
        SeedEmail::new(
            "m-api-1",
            "t-api-latency",
            lucas(),
            "API 延遲追蹤：p95 上升",
            ago(now, 6, 4, 0),
            r#"Alex，

從週二開始，`/v1/workspaces/:id/notes` 的 p95 從 180ms 上升到 420ms。我先把範圍縮小到資料庫連線池，但還沒有確定的結論。

目前觀察到：只有在早上 9–11 點的尖峰時段會發生，而且與搜尋請求高度重疊。今天會再收集一輪 slow query log。

Lucas"#,
        )
        .tag(&["work"])
        .cover("product"),
    );
    ctx.add(
        SeedEmail::new(
            "m-api-2",
            "t-api-latency",
            lucas(),
            "Re: API 延遲追蹤：找到原因了",
            ago(now, 6, 1, 0),
            r#"Alex，

找到原因了：搜尋端點在每次請求都重新建立 FTS 連線，尖峰時把連線池吃滿。

我已經把連線改成共用 pool，並加上 30 秒快取；在預備環境壓測 p95 回到 160ms，比原本還快一點。修補會跟著 PR #482 一起上。

Lucas"#,
        )
        .tag(&["work"])
        .cover("product"),
    );

    ctx.add(
        SeedEmail::new(
            "m-hana-icons",
            "t-hana-icons",
            hana(),
            "新圖示組 draft v2",
            ago(now, 6, 9, 0),
            r#"Alex，

新圖示組第二版來了，這次把線寬統一成 1.75px，並補上 16px 的簡化版本（拿掉內部的細節線）。

![圖示與幾何研究](/api/media/design?w=1200)

## 這版調整

- 所有圓角改為 2px 半徑，在小尺寸下更清晰。
- 圖示容器由 24px 改為 20px，降低側邊欄的視覺重量。
- 「封存」與「下載」兩個圖示容易混淆，已重新設計：封存改成盒子加上向下箭頭。

請幫我看一下「封存」與「刪除的郵件」的辨識度，如果沒問題我下週會產生 SVG sprite。

Hana"#,
        )
        .tag(&["design"])
        .cover("design"),
    );

    ctx.add(
        SeedEmail::new(
            "m-crit-1",
            "t-crit",
            maya(),
            "週五 design crit 筆記",
            ago(now, 7, 3, 0),
            r#"Hi 大家，

謝謝今天來參加 crit 的每個人，我把討論整理成以下幾點：

## 共識

- Checkout 的錯誤訊息改為**行內顯示**，並在欄位上緣保留紅色提示，不再用頂部 toast。
- 行動版結帳由四步縮成三步，地址與付款合併。
- 「稍後再說」不是一個好的按鈕文案，改成「**繼續選購**」。

## 待確認

- 錯誤狀態的無障礙標籤由 Maya 補齊，週三前給 Hana 確認。
- Token 命名請 Lucas 跟 Hana 對一次，避免 `accent` 與 `ember` 混用。

下週五同一時間，主題是「空狀態與引導」。

Maya"#,
        )
        .tag(&["work", "design"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-crit-2",
            "t-crit",
            me(),
            "Re: 週五 design crit 筆記",
            ago(now, 6, 22, 0),
            r#"Maya，

筆記很清楚，謝謝整理。空狀態那場我會帶兩個實際案例來分享（一個是搜尋沒有結果，一個是第一次使用的工作台）。

另外提一個小想法：行內錯誤訊息可以一併考慮「整欄變紅」與「只紅輸入框」兩種模式，我們可以在 crit 上快速投票。

Alex"#,
        )
        .folder("sent")
        .to(vec![maya()])
        .tag(&["work", "design"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-wholesale-1",
            "t-wholesale",
            sofia(),
            "批發合作詢問：Kumo 選物系列",
            ago(now, 8, 2, 0),
            r#"Alex 您好，

我是 Orbit Market 的 Sofia。我們正在規劃明年春季的「獨立咖啡品牌選物」專區，注意到 Northstar Studio 協助 Kumo Coffee 打造的品牌識別，非常喜歡那個溫暖又克制的方向。

想請問你們是否接受零售品牌的視覺顧問合作？如果方便，希望能安排 30 分鐘線上聊聊，了解彼此的期待與時程。

Sofia Almeida  
Partnerships · Orbit Market"#,
        )
        .tag(&["work"])
        .cover("coffee"),
    );
    ctx.add(
        SeedEmail::new(
            "m-wholesale-2",
            "t-wholesale",
            me(),
            "Re: 批發合作詢問：Kumo 選物系列",
            ago(now, 7, 20, 0),
            r#"Sofia 您好，

謝謝你的來信，也謝謝你喜歡 Kumo 的品牌識別。我們對零售品牌的視覺顧問合作有興趣，明年 2–4 月剛好有一段產能。

下週三或週四上午 10:30 方便線上聊嗎？方便的話請提供預計的合作範圍與決策流程，我們可以先準備初步想法。

Alex Lin  
Northstar Studio"#,
        )
        .folder("sent")
        .to(vec![sofia()])
        .tag(&["work"]),
    );

    // ---------------- Inbox · older updates & notifications ----------------
    ctx.add(
        SeedEmail::new(
            "m-fieldnotes-147",
            "t-fieldnotes-147",
            nora(),
            "Fieldnotes #147 · Notes on slow mornings",
            ago(now, 8, 8, 0),
            r#"**Fieldnotes Weekly** · Issue #147

![冬日山景](/api/media/alpine?w=1200)

## 慢下來的早晨

這週降溫了。我開始把鬧鐘往後調 20 分鐘，不是為了多睡，而是為了讓早晨不要一開始就充滿「來不及」。

三個小小的實驗：

1. 起床後 30 分鐘不看信箱，只喝水與看窗外。
2. 早餐不配新聞，改聽一張完整的專輯。
3. 出門前寫下一件「今天最重要的事」，只寫一件。

> 慢不是效率的相反，而是把注意力還給真正重要的事。

下週見，  
Nora

---

Fieldnotes Weekly · 每週一封，關於專注、工作與生活。"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("alpine"),
    );

    ctx.add(
        SeedEmail::new(
            "m-lumen-card",
            "t-lumen-card",
            grace(),
            "信用卡電子帳單：11 月",
            ago(now, 9, 3, 0),
            r#"Alex 您好，

您的 Lumen Bank 信用卡 11 月電子帳單已出帳，本期應繳總額為 **NT$ 38,420**，繳款截止日為 **12 月 22 日**。

## 帳單摘要

| 項目 | 金額 |
| --- | --- |
| 上期應繳 | NT$ 41,280 |
| 本期新增 | NT$ 38,420 |
| 已繳金額 | NT$ 41,280 |
| 本期應繳 | NT$ 38,420 |

本期新增消費主要為差旅（京都住宿）與線上軟體訂閱。可於網路銀行查看完整明細，或申請紙本補寄。

Grace Liu  
Card Services · Lumen Bank"#,
        )
        .cat("updates")
        .tag(&["finance", "updates"])
        .cover("paper"),
    );

    ctx.add(
        SeedEmail::new(
            "m-hikari-promo",
            "t-hikari-promo",
            hikari(),
            "2027 早鳥滑雪：北海道星野 5 日",
            ago(now, 10, 2, 0),
            r#"Alex 您好，

Hikari Travel 2027 早鳥滑雪行程開放預訂！北海道星野度假村 5 日（1/18、2/8、2/22 出發），含來回機票、纜車票與四晚住宿。

![北海道雪季](/api/media/alpine?w=1200)

- **早鳥優惠**：12/31 前報名現折 NT$ 5,000
- **適合程度**：初中級滑雪者，含兩日團體課程
- **住宿**：星野 Tomamu The Tower，四人一室

回覆這封信或來電 +886 2 5550 0188 即可索取行程表。

Hikari Travel"#,
        )
        .cat("updates")
        .tag(&["travel", "updates"])
        .cover("alpine")
        .snippet("Hikari Travel 2027 早鳥滑雪行程開放預訂！北海道星野度假村 5 日，12/31 前報名現折 NT$ 5,000。"),
    );

    ctx.add(
        SeedEmail::new(
            "m-hr-holiday",
            "t-hr-holiday",
            northstar_people(),
            "年末假期辦公室開放時間",
            ago(now, 11, 1, 0),
            r#"各位同仁好，

年末與年初的辦公室開放時間如下，請大家提前安排工作與門禁卡：

- **12/24（四）**：正常開放，17:00 提前關閉。
- **12/25（五）**：例假日，不開放。
- **12/28–12/31**：開放時間 10:00–18:00，空調與咖啡機正常運作。
- **1/1（五）**：元旦，不開放。
- **1/2（六）起**：恢復正常。

連假期間如需進入倉庫或會議室，請提前一天向 People 團隊登記。祝大家有個好好休息的年末。

Northstar People"#,
        )
        .cat("updates")
        .tag(&["work", "updates"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-atlas-security",
            "t-atlas-security",
            atlas(),
            "安全通知：已處理的異常登入嘗試",
            ago(now, 12, 4, 0),
            r#"Hi Alex，

我們在 12 月 4 日 03:12 (UTC+8) 偵測到針對您的 Atlas Cloud 帳號的異常登入嘗試，來源為未授權的 IP 位址。該嘗試已被我們的自動化防護阻擋，**沒有任何資料被存取**。

## 我們做了什麼

- 暫時封鎖來源 IP 並提高該帳號的風險評分。
- 寄送此通知，並建議您檢查 MFA 裝置是否仍在使用。

## 建議您

1. 確認兩步驟驗證仍綁定目前的裝置。
2. 檢查最近的 API token，如有不認得的項目請立即撤銷。

若對此事有任何疑問，直接回覆此信即可聯繫安全團隊。

Atlas Cloud Security"#,
        )
        .cat("updates")
        .tag(&["updates"]).cover("chart"),
    );

    ctx.add(
        SeedEmail::new(
            "m-kumo-points",
            "t-kumo-points",
            kumo(),
            "會員點數將於月底到期",
            ago(now, 13, 2, 0),
            r#"嗨 Alex，

提醒你，帳戶中有 **240 點 Kumo 會員點數** 將於 12 月 31 日到期，可折抵 NT$ 240 的店內消費或線上訂購。

不確定要買什麼嗎？本週最受歡迎的是：

- 衣索比亞 Bensa（淺中焙）— 白桃與佛手柑
- 哥倫比亞 Huila（中焙）— 焦糖與烤堅果
- 冬季濾掛禮盒（10 入）— 適合送人

回覆這封信或到店告訴我們即可使用點數。

Kumo Coffee"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("coffee"),
    );

    ctx.add(
        SeedEmail::new(
            "m-roadmap-workshop",
            "t-roadmap-workshop",
            maya(),
            "2027 產品路線圖工作坊（1/8）",
            ago(now, 14, 3, 0),
            r#"Hi Alex，

想邀請你參加 1 月 8 日（四）的 2027 產品路線圖工作坊，時間是 13:30–17:00，地點在工作室三樓。會前請先想三個問題：

1. 明年最想「停止」做的一件事是什麼？
2. 哪個客群的聲音我們最常忽略？
3. 如果只能交付一個成果，那會是什麼？

![工作室討論空間](/api/media/studio?w=1200)

當天會用 FigJam 共筆，不需要準備簡報。下午茶會準備 Kumo 的豆子與燕麥奶。

Maya"#,
        )
        .star()
        .tag(&["work"])
        .cover("studio"),
    );

    ctx.add(
        SeedEmail::new(
            "m-atlas-deploy",
            "t-atlas-deploy",
            atlas(),
            "部署 #1842 成功：atlas-web",
            ago(now, 15, 5, 0),
            r#"Deployment **#1842** to `atlas-web` succeeded.

- **Commit**: `a31f9c2` — fix(dashboard): keep filter state across reloads
- **Environment**: production
- **Duration**: 4m 18s
- **URL**: https://atlas-web.example.com

All health checks passed. This is an automated notification from Atlas Cloud."#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("product"),
    );

    ctx.add(
        SeedEmail::new(
            "m-fieldnotes-146",
            "t-fieldnotes-146",
            nora(),
            "Fieldnotes #146 · The shape of a week",
            ago(now, 16, 2, 0),
            r#"**Fieldnotes Weekly** · Issue #146

![紙張與編排靈感](/api/media/paper?w=1200)

## 一週的形狀

如果把一週畫成一座山，你的山頂會落在星期三還是星期五？這週我試著把重要的工作集中在二、三、四的上午，把星期一留給整理與回信，星期五留給收尾與散步。

結果意外地好：不是因為做了更多，而是因為**減少了切換**。

> 把同類的事情放在一起，時間會變得比較厚。

下週見，  
Nora"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("paper"),
    );

    ctx.add(
        SeedEmail::new(
            "m-orbit-confirm",
            "t-orbit-confirm",
            orbit(),
            "訂單確認 #ORB-7712-4821",
            ago(now, 18, 1, 0),
            r#"Alex 您好，

感謝您在 Orbit Market 訂購。您的訂單已成立，明細如下：

| 商品 | 數量 | 小計 |
| --- | --- | --- |
| 北歐陶杯組（燕麥白） | 1 | NT$ 1,680 |
| 亞麻餐巾（霧灰，2 入） | 1 | NT$ 620 |
| 運費 | — | NT$ 0 |
| **合計** | | **NT$ 2,300** |

我們會在出貨當天寄送通知。若需要更改收件資訊，請於 24 小時內回覆。

Orbit Market"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("coffee"),
    );

    ctx.add(
        SeedEmail::new(
            "m-form-61",
            "t-form-61",
            camille(),
            "Dispatch 61 — 關於椅子，也關於等待",
            ago(now, 20, 2, 0),
            r#"**FORM & FUNCTION · DISPATCH 61**

![光線與空間](/api/media/interior?w=1200)

## 關於椅子，也關於等待

一把好椅子會讓人坐下來，但真正迷人的是它讓人**不想急著起來**。這週我們重讀了 1970 年代幾份關於公共空間座椅的研究，發現「可以自由移動的椅子」總是最受歡迎。

- 可移動，意味著使用者能決定自己與他人的距離。
- 稍微向後傾的椅背，會讓談話時間延長 18%。
- 木頭的温度比金屬更適合長時間接觸。

下封見，  
Camille"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("interior"),
    );

    ctx.add(
        SeedEmail::new(
            "m-finance-policy",
            "t-finance-policy",
            priya(),
            "2027 差旅費用申報方式調整",
            ago(now, 21, 4, 0),
            r#"各位同仁好，

自 2027 年 1 月 1 日起，差旅費用申報將有兩項調整：

1. **機票與住宿**：一律透過 People 團隊預訂，不再接受個人先刷卡後申報（特殊情況需事前書面核准）。
2. **每日餐飲津貼**：國內 NT$ 600、國外 NT$ 1,200，不需逐筆檢附發票，但超額部分仍需單據。

新的表單會在 12 月底上線，屆時再寄送操作說明。過渡期（1 月）若有疑問，直接回覆這封信。

Priya  
Finance Operations"#,
        )
        .tag(&["finance", "work"])
        .snippet("自 2027 年 1 月 1 日起，機票與住宿一律透過 People 團隊預訂，每日餐飲津貼調整為國內 NT$ 600、國外 NT$ 1,200。"),
    );

    ctx.add(
        SeedEmail::new(
            "m-hikari-tips",
            "t-hikari-tips",
            hikari(),
            "冬季京都旅行小提醒",
            ago(now, 22, 3, 0),
            r#"Alex 您好，

距離出發還有兩週，以下是冬季京都旅行的幾個小提醒：

![冬日庭園](/api/media/garden?w=1200)

- **穿著**：洋蔥式穿法最實用，室內暖氣強，建議穿好脫的外套。
- **交通**：12/29–1/3 期間部分巴士減班，地鐵與步行會更機動。
- **參拜**：初詣人潮多，建議清晨前往下鴨神社；跨年夜知恩院周邊 22:00 後交通管制。
- **網路**：關西機場取件 Wi-Fi 分享器已包含在您的訂單中。

有任何問題，回覆這封信即可。

Hikari Travel"#,
        )
        .cat("updates")
        .tag(&["travel", "updates"])
        .cover("garden"),
    );

    ctx.add(
        SeedEmail::new(
            "m-pulse-recap",
            "t-pulse-recap",
            pulse(),
            "活動回顧：Slow Interfaces 交流夜",
            ago(now, 24, 2, 0),
            r#"謝謝當晚一起參與的朋友，

超過 120 位設計師、工程師與產品夥伴在光點藝廊度過了一個很棒的夜晚。三場閃電講與圓桌對談的錄影整理如下：

![夜色中的會場](/api/media/night?w=1200)

## 三個留下來的句子

- 「延遲不是缺點，有時候它是一種尊重。」
- 「不是每個狀態都需要動畫，安靜也是一種回饋。」
- 「最快的介面，是使用者不需要思考下一步的介面。」

簡報與照片已上傳到共用雲端，下個月我們會公布 2027 年的活動行事曆。

Pulse Studio"#,
        )
        .cat("updates")
        .tag(&["design", "updates"])
        .cover("night"),
    );

    ctx.add(
        SeedEmail::new(
            "m-lumen-alert",
            "t-lumen-alert",
            lumen(),
            "交易通知：卡片消費 NT$ 1,280",
            ago(now, 25, 1, 0),
            r#"親愛的客戶您好，

您的 Lumen Bank 信用卡（末四碼 4821）於 12 月 18 日 19:42 有一筆消費：

- **商店**：Kumo Coffee 民生店
- **金額**：NT$ 1,280
- **狀態**：已核准

若非本人交易，請立即致電 24 小時客服 0800-555-018。此為系統自動通知，請勿直接回覆。

Lumen Bank"#,
        )
        .cat("updates")
        .tag(&["finance", "updates"]),
    );

    ctx.add(
        SeedEmail::new(
            "m-atlas-incident",
            "t-atlas-incident",
            atlas(),
            "事件報告：亞洲區域網路延遲（已解決）",
            ago(now, 27, 2, 0),
            r#"Hi Alex，

我們已完成 11 月 16 日亞洲區域網路延遲事件的根因分析。事件持續 23 分鐘，影響 ap-northeast-1 的部分請求。

## 根因

負載平衡器的健康檢查設定在自動擴容時沒有同步更新，導致新節點短暫被標記為不健康。

## 改善措施

1. 健康檢查設定改為隨服務版本一起部署。
2. 擴容時新增 20 秒的暖機等待。
3. 事件期間的自動通知改為 5 分鐘內發出。

完整報告可在控制台的「事件記錄」中查看。

Atlas Cloud Reliability Team"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("chart"),
    );

    ctx.add(
        SeedEmail::new(
            "m-orbit-picks",
            "t-orbit-picks",
            orbit(),
            "為你精選：冬季選物 85 折",
            ago(now, 28, 2, 0),
            r#"Alex 您好，

冬季選物企劃開跑，我們從 80 個獨立品牌中選出 12 件適合這個季節的日常物件。即日起至 12/28，指定商品 85 折。

![冬季選物](/api/media/sale?w=1200)

- **陶器**：燕麥白系列馬克杯、淺盤
- **織品**：亞麻餐巾、羊毛蓋毯
- **香氛**：雪松與苦橙葉空間噴霧

優惠已自動套用於購物車，無需輸入折扣碼。

Orbit Market"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("sale"),
    );

    ctx.add(
        SeedEmail::new(
            "m-northlight-greeting",
            "t-northlight-greeting",
            jonas(),
            "冬季問候與年度回顧",
            ago(now, 30, 2, 0),
            r#"Hi Alex，

一年又到了尾聲。今年 Northlight 完成了 14 個案子，走了 3 個國家，也認識了許多新朋友，包括你們。

![冬季海岸](/api/media/coast?w=1200)

明年我們想把節奏放慢一點，接更少但更深的案子。如果你們有類似的心情，也許可以找時間聊聊。

祝年末平安，新年愉快。

Jonas & Northlight Studio 全體"#,
        )
        .cat("updates")
        .tag(&["updates"])
        .cover("coast"),
    );

    // ---------------- Inbox · auto-generated older updates ----------------
    let auto: [(&str, &str, &str, &str, &str, &str, i64, &str); 14] = [
        ("m-old-01", "北極星", "交易通知：卡片消費 NT$ 2,640", "finance", "updates", "abstract", 31, "您的 Lumen Bank 信用卡於今日有一筆已核准消費，商店為「高鐵台中站」，金額 NT$ 2,640。若非本人交易，請立即聯繫 24 小時客服。"),
        ("m-old-02", "冬季生活", "為你精選的五個慢生活提案", "updates", "updates", "paper", 32, "這個冬天，我們想推薦五件能讓日常慢下來的小事：一封手寫卡片、一壺慢慢滴的咖啡、一段沒有目的地散步、一張只排兩件事的代辦清單，以及一個準時關機的夜晚。"),
        ("m-old-03", "雲端服務", "每週用量摘要：儲存空間與備份", "updates", "updates", "chart", 33, "本週您的備份工作全數成功，共保護 4.2 TB 資料。異地備份的保留期限為 30 天，平均還原測試時間為 12 分鐘。"),
        ("m-old-04", "電子報", "Issue #145 · 關於冬天的閱讀清單", "updates", "updates", "paper", 34, "天氣轉涼，最適合把閱讀時間拉長一點。這期我們選了三本不太厚、卻值得慢慢讀的書：一本關於設計、一本關於散步、一本關於寫信。"),
        ("m-old-05", "活動快訊", "會員電子報：12 月活動行事曆", "design", "updates", "night", 35, "12 月我們準備了三場活動：設計交流夜、年終工作坊，以及一場只限會員的清晨散步。名額有限，優先開放給電子報訂閱者。"),
        ("m-old-06", "團隊通訊", "每月團隊通訊：11 月", "work", "primary", "studio", 36, "11 月我們完成了兩場客戶工作坊、一次設計系統稽核，也迎來了一位新同事 Iris。這個月最受歡迎的內部文章是「如何寫好一封短信」。"),
        ("m-old-07", "週末日記", "週末烘焙日記：冬季配方", "updates", "updates", "coffee", 37, "這週試了一支新的冬季配方，把巴西的堅果調性與瓜地馬拉的可可尾韻混在一起，做成拿鐵時會有一點烤栗子的味道。"),
        ("m-old-08", "冬季航班", "早鳥優惠：春節後出發的日本航線", "travel", "updates", "alpine", 38, "農曆年後出發的東京、大阪與札幌航線開放早鳥預訂，指定日期來回含稅 9,800 元起。優惠只到月底，售完為止。"),
        ("m-old-09", "開放工作室", "開放工作室日：12 月場次", "design", "primary", "coast", 39, "每月最後一個週六是 Northlight 的開放工作室日。歡迎帶著你的草稿、半成品或只是一個問題來坐坐，我們會準備咖啡與一些不太好坐但很好聊的椅子。"),
        ("m-old-10", "工程進度", "倉庫進度雙週報 #06", "work", "primary", "product", 40, "這兩週完成了地板拆除與水電配管，目前進度較原定時程提前 2 天。下週將開始隔間骨架，預計週四需要團隊協助確認收納櫃的位置。"),
        ("m-old-11", "手作課程", "12 月手作課程表", "travel", "updates", "garden", 41, "12 月課程包含和紙燈籠、草木染方巾與冬日花圈。每堂課 6–8 人，材料費已含，課後可帶回自己的作品。"),
        ("m-old-12", "選物快訊", "Dispatch 60 — 空間裡的第二道光", "updates", "updates", "interior", 42, "我們總是記得主燈，卻忘了第二道光：桌燈、立燈、窗邊的反射。這期談如何用間接照明，讓一個房間在夜裡變得柔軟。"),
        ("m-old-13", "帳單通知", "電子對帳單已可下載", "finance", "updates", "paper", 44, "您的 10 月電子對帳單已產生，可登入網路銀行下載 PDF 或 CSV 檔。若您選擇紙本帳單，將於三個工作天內寄出。"),
        ("m-old-14", "新進同仁", "12 月新進同仁介紹：Iris Wang", "work", "primary", "studio", 46, "歡迎 Iris Wang 加入設計團隊，擔任產品設計師。Iris 先前在旅遊與金融科技領域累積了五年經驗，喜歡爬山與做陶。她會坐在三樓靠窗的位置，歡迎大家去打聲招呼。"),
    ];
    for (id, sender_name, subject, label, category, cover, days, intro) in auto {
        let sender = match sender_name {
            "北極星" => northstar_finance(),
            "冬季生活" => orbit(),
            "雲端服務" => atlas(),
            "電子報" => fieldnotes(),
            "活動快訊" => pulse(),
            "團隊通訊" => northstar_studio(),
            "週末日記" => kumo(),
            "冬季航班" => hikari(),
            "開放工作室" => jonas(),
            "工程進度" => finn(),
            "手作課程" => mei(),
            "選物快訊" => form(),
            "帳單通知" => lumen(),
            _ => northstar_people(),
        };
        let body = format!(
            "Hi Alex，\n\n{}\n\n## 本週提醒\n\n- 若需要調整任何設定，直接回覆這封信即可。\n- 這封信同時以 Markdown 格式存入你的 WebMailA 郵件庫，可隨時在閱讀窗格查看原始檔。\n- 所有時間均以台北時間（UTC+8）為準。\n\n祝好，\n{}\n\n---\n\n你收到這封通知，是因為你訂閱了 {} 的更新。",
            intro, sender.name, sender.name
        );
        let thread_id = format!("t-{}", &id[2..]);
        ctx.add(
            SeedEmail::new(id, &thread_id, sender, subject, ago(now, days, 3, 12), &body)
                .cat(category)
                .tag(&[label])
                .cover(cover)
                .snippet(intro),
        );
    }

    // ---------------- Sent · standalone messages ----------------
    ctx.add(
        SeedEmail::new(
            "m-sent-design-system",
            "t-sent-design-system",
            me(),
            "設計系統 2.0 上線說明",
            ago(now, 6, 5, 0),
            r#"Hi 大家，

設計系統 2.0 正式上线，這次的重點是「讓預設就是對的」：

## 更新內容

- **色彩 token**：全面改用 `ink / forest / ivory / ember / sand` 語意命名，舊的 `blue-500` 等名稱已移除。
- **表單元件**：新增錯誤、載入、唯讀三種狀態，並補齊鍵盤操作與螢幕閱讀器標籤。
- **圖示**：線寬統一為 1.75px，提供 16px 與 20px 兩種尺寸。

## 遷移步驟

1. 執行 `pnpm ds:migrate`，工具會自動替換 80% 的舊 token。
2. 手動檢查 `accent` 的用法：只保留給需要行動的提示。
3. 有無法對應的樣式，請直接在 `#design-system` 頻道貼上來。

文件與範例都在設計系統網站，有任何問題回信給我或 Hana。

Alex"#,
        )
        .folder("sent")
        .to(team())
        .tag(&["work", "design"])
        .cover("design"),
    );
    ctx.add(
        SeedEmail::new(
            "m-sent-welcome",
            "t-sent-welcome",
            me(),
            "歡迎加入 Northstar Studio",
            ago(now, 12, 2, 0),
            r#"Hi Iris，

歡迎加入 Northstar Studio！想先跟你說幾件第一天會用到的事：

- **你的信箱**：iris.wang@northstar.studio，密碼會在報到當天由 People 團隊提供。
- **座位**：三樓靠窗，跟 Maya、Hana 同一區。
- **第一週夥伴**：Hana 會帶你熟悉設計系統與檔案結構，有任何問題都可以直接找她。
- **週會**：每週一 10:30，線上線下同步。

第一天不用準備什麼，帶著好奇心来就好。如果對交通或環境有疑問，直接回覆這封信。

期待見到你！
Alex"#,
        )
        .folder("sent")
        .to(vec![contact("Iris Wang", "iris.wang@northstar.studio")])
        .tag(&["work"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-sent-thanks",
            "t-sent-thanks",
            me(),
            "謝謝大家今年的投入",
            ago(now, 16, 4, 0),
            r#"Hi 大家，

今年對我們來說是很扎實的一年：完成了 14 個專案、把設計系統真正落進產品，也第一次在京都辦了工作坊。

想特別謝謝 Maya 在產品節奏上的堅持、Hana 把品牌方向收斂得這麼清楚、Lucas 讓部署變成一件不用擔心的事，以及 Priya 把每一筆數字都照顧好。

年末假期好好休息，不用回信。明年 1 月 8 日的路線圖工作坊見！

Alex"#,
        )
        .folder("sent")
        .to(team())
        .tag(&["work"])
        .cover("studio"),
    );
    ctx.add(
        SeedEmail::new(
            "m-sent-offsite",
            "t-sent-offsite",
            me(),
            "Offsite 場地與交通調查",
            ago(now, 33, 2, 0),
            r#"Hi 大家，

明年 Q1 的兩天一夜 offsite 正在找場地，目前有三個候選：

1. **宜蘭頭城**：海邊民宿，可包棟，車程約 1 小時 20 分。
2. **新竹峨眉**：山區木屋，安靜但網路訊號較弱。
3. **苗栗三義**：老宅改建的工作空間，有大長桌與投影設備。

請在下方留言你的偏好與可配合的週末（2/20–21 或 3/6–7），我週五統整。

Alex"#,
        )
        .folder("sent")
        .to(team())
        .tag(&["work"])
        .cover("coast"),
    );

    // ---------------- Drafts ----------------
    ctx.add(
        SeedEmail::new(
            "m-draft-roadmap",
            "t-draft-roadmap",
            me(),
            "2027 年度設計目標（草稿）",
            ago(now, 0, 5, 0),
            r#"Maya、Hana，

我在想明年設計團隊的三個目標，先寫下粗略的想法，想聽聽你們的意見：

1. **把設計系統從「元件庫」推進到「決策系統」**：每個新畫面都先問「這個問題以前解決過嗎？」
2. **讓研究進入每個季度**：至少每季 6 場訪談，而且訪談筆記要在兩天內整理成 Markdown 存進共用資料夾。
3. **減少交付的排程壓力**：試行「雙週設計評審」，把決策集中在固定會議，而不是散落在訊息裡。

（待補：需要對齊工程端的產能規劃，以及與品牌攝影的預算分配。）"#,
        )
        .folder("drafts")
        .to(vec![maya(), hana()])
        .tag(&["design", "work"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-draft-jonas",
            "t-draft-jonas",
            me(),
            "給 Jonas 的攝影合約問題",
            ago(now, 2, 4, 0),
            r#"Jonas，

謝謝你上次的提案，我們內部討論後很喜歡「Between Tides」的方向。正式回覆合約前，想先確認幾件事：

- 遇雨順延的日期，是否會影響原本的報價？
- 肖像權與社群使用的授權範圍，是否包含 2027 整年？
- 後期調色的來回次數上限是幾次？

（待補：等 Priya 確認預算認列方式後再送出。）"#,
        )
        .folder("drafts")
        .to(vec![jonas()]),
    );
    ctx.add(
        SeedEmail::new(
            "m-draft-blog",
            "t-draft-blog",
            me(),
            "部落格文章：為什麼我們把郵件存成 Markdown",
            ago(now, 4, 6, 0),
            r#"# 為什麼我們把郵件存成 Markdown

我們每天收到的信件，多半被鎖在別人的資料庫裡。想搜尋三年前的一封報價、想離線閱讀、想換一個工具，都只能看服務商願不願意支援。

WebMailA 的作法很簡單：**每一封郵件在抵達時，就轉換成一個帶 front matter 的 `.md` 檔。**

## 一個檔案，三個好處

- **可讀**：用任何文字編輯器打開都能讀，不需要資料庫或專用軟體。
- **可攜**：整個信箱就是一個資料夾，備份、版本控制、同步都很直接。
- **可組合**：front matter 保留寄件人、時間、標籤與附件清單，其他工具也能解析。

（待補：加上實際的 `.md` 範例，以及與 IMAP 同步的設計說明。）"#,
        )
        .folder("drafts")
        .to(vec![])
        .tag(&["work", "design"])
        .cover("paper"),
    );

    // ---------------- Archive ----------------
    ctx.add(
        SeedEmail::new(
            "m-arch-brief",
            "t-arch-brief",
            maya(),
            "WebMailA 產品需求文件 v2（核定版）",
            ago(now, 19, 3, 0),
            r#"Alex，

產品需求文件 v2 已由大家核定，附件是最終版本。幾個重點再整理一次：

- **虛擬化**：清單與格線模式都要只渲染可見範圍，目標是 1,000 封郵件仍維持 60fps。
- **Markdown 歸檔**：每封郵件都要有 front matter 與正文 `.md`，附件放在獨立資料夾。
- **圖片載入**：列表、格線與信件內文都只在進入可視區域時才載入。
- **OnlyOffice**：DOCX / XLSX / PPTX 可線上開啟，編輯結果回存到附件。

M1 的範圍是先以內建示範資料把完整互動跑通，M3 再接入真正的 IMAP / SMTP。

Maya"#,
        )
        .folder("archive")
        .star()
        .tag(&["work", "design"])
        .cover("product")
        .attach(&["brief"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-budget",
            "t-arch-budget",
            priya(),
            "2027 行銷預算初稿",
            ago(now, 22, 2, 0),
            r#"Hi Alex，

2027 行銷預算初稿完成，全年合計 **NT$ 5,280,000**，比今年增加約 9%。主要增加在 Q1 的品牌活動與 Q4 的上市投放。

## 季度分配

| 季度 | 品牌活動 | 內容製作 | 社群投放 |
| --- | --- | --- | --- |
| Q1 | 420,000 | 180,000 | 240,000 |
| Q2 | 360,000 | 220,000 | 300,000 |
| Q3 | 300,000 | 260,000 | 280,000 |
| Q4 | 520,000 | 240,000 | 360,000 |

想請你確認 Q1 的品牌活動金額是否符合明年春季攝影的規劃。明細在附件。

Priya"#,
        )
        .folder("archive")
        .tag(&["finance", "work"])
        .cover("chart")
        .attach(&["budget"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-kyoto-site",
            "t-arch-kyoto-site",
            hana(),
            "京都工作室場勘紀錄",
            ago(now, 25, 2, 0),
            r#"Alex，

上週在京都看了四個可能的 workshop 場地，最後覺得「紙燈籠工房」附近的那棟町家最合適：一樓有大長桌與對外窗，二樓可以容納 10 人住宿，走路 6 分鐘到鴨川。

![京都街區](/api/media/kyoto?w=1200)

## 優缺點

- **優點**：自然採光好、離車站近、房東願意接受短期合作。
- **缺點**：沒有電梯，大型器材需人工搬運；冬天暖氣較慢。
- **價位**：3 月淡季每晚 ¥48,000（含清潔費）。

如果 2027 年確定要辦，建議 1 月底前先付訂金卡位。

Hana"#,
        )
        .folder("archive")
        .tag(&["design", "travel"])
        .cover("kyoto")
        .attach(&["kyoto_map"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-audit",
            "t-arch-audit",
            hana(),
            "Design system audit — final report",
            ago(now, 28, 2, 0),
            r#"Hi team,

The audit is complete. Across 46 screens we found 112 unique button variants and 37 shades of grey. The final report recommends consolidating to **5 button intents** and a **9-step neutral scale**.

## Key findings

- **Buttons**: 68% of variants differ only by 1–2px padding or radius.
- **Color**: 14 greys are visually indistinguishable; token naming is inconsistent between web and email templates.
- **Accessibility**: 9% of secondary text fails WCAG AA contrast.
- **Icons**: stroke widths range from 1.2px to 2.4px.

The full audit and proposed token table are attached. Next step is a 60-minute working session to agree on migration order.

Hana"#,
        )
        .folder("archive")
        .star()
        .tag(&["design", "work"])
        .cover("design")
        .attach(&["tokens", "brand_doc"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-offsite",
            "t-arch-offsite",
            maya(),
            "Summer offsite recap",
            ago(now, 34, 2, 0),
            r#"Hi 大家，

兩天的 offsite 結束了，謝謝每個人願意把手機放下、好好說話。我們在頭城海邊完成了三件事：

1. 對齊 2027 的產品北極星：「讓專注回到工作本身」。
2. 決定把設計評審改成雙週一次，並固定寫下決策。
3. 每個人都分享了一個「今年想停止做的事」。

![海邊工作坊](/api/media/coast?w=1200)

照片與共筆在共用雲端。下週一週會我們會把行動項目分派到人。

Maya"#,
        )
        .folder("archive")
        .tag(&["work"])
        .cover("coast"),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-atlas-contract",
            "t-arch-atlas-contract",
            ethan(),
            "合約續約：Atlas Cloud Enterprise",
            ago(now, 18, 2, 0),
            r#"Hi Alex，

Northstar Studio 的 Enterprise 方案將於 2027 年 1 月 31 日到期。續約方案如下：

- **期間**：2027-02-01 – 2028-01-31
- **月費**：US$ 540（原價 US$ 600，年繳 9 折）
- **包含**：3 個 c7g.large 節點、5 TB 物件儲存、優先技術支援
- **新增**：亞洲區異地備份與 30 天還原保證

若在 12/31 前完成續約，可再鎖定 2027 全年匯率。需要我把合約寄給 Priya 嗎？

Ethan Park  
Atlas Cloud"#,
        )
        .folder("archive")
        .tag(&["finance", "work"])
        .cover("product"),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-photo",
            "t-arch-photo",
            jonas(),
            "品牌攝影 moodboard 第一版",
            ago(now, 30, 2, 0),
            r#"Alex，

附上春季品牌攝影的 moodboard 第一版。我們想捕捉的是「光線剛好經過的那一刻」：亞麻布上的斜陽、剛沖好的咖啡、海岸線上的薄霧。

![海岸攝影概念](/api/media/coast?w=1200)

主要參考三位攝影師：一位拍靜物、一位拍海岸、一位專注於人物側臉。完整 moodboard 在附件，想聽聽你的第一印象。

Jonas"#,
        )
        .folder("archive")
        .tag(&["design"])
        .cover("coast")
        .attach(&["moodboard"]),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-orbit-recon",
            "t-arch-orbit-recon",
            sofia(),
            "Orbit Market 年度對帳完成",
            ago(now, 36, 2, 0),
            r#"Alex 您好，

Orbit Market 2026 年度的合作對帳已完成，全年結算金額為 NT$ 486,200，差異為 0。電子發票與對帳明細已寄至財務信箱，紙本領據將於月底前掛號寄出。

謝謝這一年來的合作，期待明年繼續。

Sofia  
Orbit Market"#,
        )
        .folder("archive")
        .tag(&["finance"])
        .cover("coffee"),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-fieldnotes-144",
            "t-arch-fieldnotes-144",
            nora(),
            "Fieldnotes #144 · On keeping a commonplace book",
            ago(now, 42, 2, 0),
            r#"**Fieldnotes Weekly** · Issue #144

![紙張與筆記](/api/media/paper?w=1200)

## 關於常識本（commonplace book）

從文藝復興到現在，許多創作者都維持同一個習慣：把讀到的好句子、聽到的想法、偶然的觀察抄進同一本筆記。不是為了收藏，而是為了讓它們在未來某一天彼此相遇。

今天就可以開始：選一個你不會弄丟的地方，每次只抄一句話，寫上日期。

下週見，  
Nora"#,
        )
        .folder("archive")
        .cat("updates")
        .tag(&["updates"])
        .cover("paper"),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-atlas-incident-old",
            "t-arch-atlas-incident-old",
            atlas(),
            "服務狀態週報：所有系統正常",
            ago(now, 45, 2, 0),
            r#"Atlas Cloud weekly status — all systems operational.

- **API availability**: 99.99%
- **Build minutes used**: 412 / 1,000
- **Storage**: 3.9 TB / 5 TB
- **Open support tickets**: 0

No action is required. Thank you for building with Atlas Cloud."#,
        )
        .folder("archive")
        .cat("updates")
        .tag(&["updates"])
        .cover("chart"),
    );
    ctx.add(
        SeedEmail::new(
            "m-arch-contract-signed",
            "t-arch-contract-signed",
            jonas(),
            "2026 品牌攝影合約（已簽回）",
            ago(now, 50, 2, 0),
            r#"Hi Alex，

合約已用印並簽回，附件是雙方簽署版本，請留存。拍攝日期為 2026 年 3 月 16–18 日，集合地點與造型清單我會在兩週前寄出。

期待合作！

Jonas"#,
        )
        .folder("archive")
        .tag(&["work", "design"])
        .cover("studio")
        .attach(&["press_kit"]),
    );

    // ---------------- Junk ----------------
    ctx.add(
        SeedEmail::new(
            "m-junk-1",
            "t-junk-1",
            contact("Lucky Rewards", "winner@lucky-rewards.example"),
            "恭喜！您獲得免費 iPad Pro",
            ago(now, 3, 2, 0),
            r#"恭喜您！

系統隨機抽中您的電子郵件地址，您將獲得一台全新 iPad Pro。只需在 24 小時內點擊以下連結並支付 NT$ 99 運費即可領取。

（基於安全考量，WebMailA 不會將此類郵件中的連結轉為可點擊。）

Lucky Rewards 活動小組"#,
        )
        .unread()
        .snippet("系統隨機抽中您的電子郵件地址，您將獲得一台全新 iPad Pro。只需在 24 小時內點擊連結並支付運費即可領取。"),
    );
    ctx.add(
        SeedEmail::new(
            "m-junk-2",
            "t-junk-2",
            contact("Growth Hack Pro", "seo@growth-hack.example"),
            "SEO 排名保證首頁 — 限時 5 折",
            ago(now, 6, 2, 0),
            r#"想要讓您的網站在 Google 搜尋結果排名第一嗎？

我們擁有獨家「白帽 + 灰帽」技術，保證 30 天內將您的關鍵字推上首頁。本月限時 5 折，名額只剩 3 位。

回覆「SEO」即可取得報價。

Growth Hack Pro"#,
        )
        .unread()
        .snippet("我們擁有獨家技術，保證 30 天內將您的關鍵字推上首頁。本月限時 5 折，名額只剩 3 位。"),
    );
    ctx.add(
        SeedEmail::new(
            "m-junk-3",
            "t-junk-3",
            contact("Crypto Alpha", "alpha@crypto-alpha.example"),
            "加密貨幣套利機會，每週 20% 回報",
            ago(now, 15, 2, 0),
            r#"親愛的投資人，

我們的 AI 套利機器人已在亞洲市場穩定運作 18 個月，平均每週回報 20%，零風險。最低入金只要 500 USDT。

名額有限，請立即回覆此信索取邀請碼。

Crypto Alpha"#,
        )
        .snippet("我們的 AI 套利機器人已在亞洲市場穩定運作 18 個月，平均每週回報 20%，零風險。"),
    );

    // ---------------- Trash ----------------
    ctx.add(
        SeedEmail::new(
            "m-trash-1",
            "t-trash-1",
            northstar_people(),
            "已取消：週五下午茶聚會",
            ago(now, 9, 2, 0),
            r#"各位同仁好，

原定本週五 15:30 的下午茶聚會因場地臨時整修取消，將改期至下週五同一時間，地點不變（三樓茶水間）。

造成不便敬請見諒。

Northstar People"#,
        )
        .folder("trash"),
    );
    ctx.add(
        SeedEmail::new(
            "m-trash-2",
            "t-trash-2",
            form(),
            "舊電子報：秋季選物",
            ago(now, 16, 2, 0),
            r#"**FORM & FUNCTION · 秋季選物**

秋天適合把家裡重新整理一次。這期我們選了亞麻毯、胡桃木托盤與一盞暖色桌燈，希望它們能陪你度過慢慢變長的黑夜。

（你已取消訂閱此電子報。）"#,
        )
        .folder("trash")
        .cat("updates"),
    );

    SeedOutput { emails: ctx.emails, files: ctx.files }
}
