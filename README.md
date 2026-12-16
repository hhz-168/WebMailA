# WebMailA

> 現代、順手、把每封郵件都存成 Markdown 的郵件客戶端。  
> Web（Docker）／Windows 桌面／Linux 桌面共用同一套 Svelte 5 前端與 Rust（Axum）後端。

## 亮點

- **Markdown 原生郵件庫**：每封郵件都是一個 `.md` 檔（YAML front matter + Markdown 內文），附件與圖片放在同一個資料夾，可用任何編輯器打開、用 Git 備份。
- **Hotmail 式三欄工作台，但更順手**：
  - 左側森林色導覽（資料夾未讀數、標籤、郵件庫路徑與即時虛擬化統計）
  - 上方 Omni Search（支援 `from:`、`is:unread`、`has:attachment`、`is:starred` 等運算子）
  - 中間清單／格狀雙模式，右側對話閱讀窗格與 **`.md` 原始檔**分頁
  - 鍵盤流：`J`／`K` 切換、`Enter` 開啟、`E` 封存、`#` 刪除、`R` 回覆、`A` 全部回覆、`S` 星號、`U` 已讀／未讀、`C` 撰寫、`G` 切換清單／格狀、`/` 搜尋、`Ctrl/⌘+K` 指令面板、`?` 快捷鍵說明
- **真正的虛擬清單／虛擬網格**：不論 1 封還是 50,000 封，DOM 中永遠只有視窗內＋overscan 的少量項目；格狀模式會依容器寬度動態算欄數。
- **圖片只在使用者看得到時才載入**：清單封面、格狀卡片封面與 Markdown 內文圖片都使用 `IntersectionObserver`（`rootMargin: 0px`），沒滑進可視區就不發出圖片請求。
- **OnlyOffice 線上一鍵編輯**：`.docx`／`.xlsx`／`.pptx`／`.odt`／`.ods`／`.odp`／`.rtf`／`.csv` 附件可在內嵌視窗用 OnlyOffice Document Server 開啟；編輯後由 Document Server 簽章回呼自動寫回 Markdown 郵件庫內的原始附件。
- **可用的假資料**：第一次啟動會自動產生豐富的示範信件、對話串、標籤、圖片、Markdown 排版與多種 Office 附件（含可線上編輯的範例文件）。
- **三種交付形態**：
  - Web + Docker（Axum 伺服器直接提供前端靜態檔）
  - Windows 桌面（Tauri v2，內嵌 Axum 後端）
  - Linux 桌面（Tauri v2，同上）

## 架構

```
WebMailA/
├─ crates/
│  ├─ webmail-core/     # 領域模型、Markdown 郵件庫（go 無關的純 Rust）、OnlyOffice 簽章、示範資料
│  └─ webmail-server/   # Axum REST API + OnlyOffice 編輯頁 + 靜態前端伺服
├─ src-tauri/           # Tauri v2 桌面殼層（啟動內嵌 Axum、開外部瀏覽器）
├─ web/                 # Svelte 5（Runes）+ Vite + TypeScript 前端
├─ Dockerfile
├─ docker-compose.yml   # WebMailA + OnlyOffice Document Server
└─ Cargo.toml           # Rust workspace
```

- 桌面版：Tauri 啟動時在 `127.0.0.1` 隨機埠啟動 `webmail-server`，前端透過 `api_base` IPC 取得位址，之後所有 API 與 Web 版完全一致。
- Web 版：同一個 Axum 伺服器提供 `/api/*` 與建置後的 Svelte 靜態檔。
- 郵件資料預設在 `./data`（Docker 為 `/data` volume；桌面版在系統 AppData 目錄）。

## 快速開始

### 1. Web 開發模式

```powershell
# 終端 A：Rust 後端（預設 http://127.0.0.1:8080）
cargo run -p webmail-server

# 終端 B：Vite 前端（預設 http://127.0.0.1:1420，/api 代理到後端）
corepack pnpm --dir web dev
```

開啟 <http://127.0.0.1:1420>。

### 2. 桌面版開發模式（Tauri v2）

```powershell
corepack pnpm --dir web tauri dev
```

（第一次需要編譯 Rust 與前端，之後是增量編譯。）

### 3. Docker Compose（Web + OnlyOffice）

```powershell
copy .env.example .env    # 可選：先改 ONLYOFFICE_JWT_SECRET
docker compose up -d --build
```

- WebMailA：<http://localhost:8080>
- OnlyOffice Document Server：<http://localhost:8082>（由 WebMailA 內嵌使用）

OnlyOffice 首次啟動需要約 30–60 秒初始化；等 `http://localhost:8082/healthcheck` 回 `true` 後，在信件中點 Office 附件即可線上編輯。編輯器關閉或自動儲存時，Document Server 會回呼 WebMailA，把更新後的檔案寫回附件，Markdown 記錄也會同步更新。

> 若從區網其他裝置連線，請在 `.env` 把 `ONLYOFFICE_PUBLIC_URL` 改成 `http://<你的電腦 IP>:8082`，並確認防火牆放行 8080／8082。

#### 只建置 WebMailA 映像（不啟動 OnlyOffice）

```powershell
docker build -t webmaila:local .
docker run --rm -p 8080:8080 -v webmaila-data:/data webmaila:local
```

此模式仍可完整使用郵件功能；Office 附件會顯示「OnlyOffice 未連線」並提供下載。

## OnlyOffice 設定（非 Docker 開發）

後端透過環境變數啟用 OnlyOffice：

| 變數 | 說明 | 範例 |
| --- | --- | --- |
| `WEBMAIL_ONLYOFFICE_PUBLIC_URL` | 瀏覽器可連到的 Document Server 位址 | `http://localhost:8082` |
| `WEBMAIL_ONLYOFFICE_JWT_SECRET` | 與 Document Server 共用的 JWT secret（HS256） | 隨機長字串 |
| `WEBMAIL_BACKEND_URL` | Document Server 回呼／下載檔案的後端位址 | Docker：`http://webmaila:8080` |
| `WEBMAIL_PUBLIC_URL` | WebMailA 對外網址 | `http://localhost:8080` |
| `WEBMAIL_DATA_DIR` | 郵件庫資料目錄 | `./data` |
| `WEBMAIL_STATIC_DIR` | 建置後的前端 `dist` 目錄 | `./web/dist` |

未設定 `WEBMAIL_ONLYOFFICE_PUBLIC_URL` 與 `WEBMAIL_ONLYOFFICE_JWT_SECRET` 時，Office 附件可正常下載，點擊開啟會看到 Docker Compose 設定指引。

## 郵件庫格式

```
data/
└─ vault/
   ├─ mail/
   │  ├─ inbox/
   │  │  └─ <email-id>.md          # YAML front matter + Markdown 內文
   │  ├─ sent/ drafts/ archive/ junk/ trash/
   ├─ attachments/<email-id>/...   # 原始附件（OnlyOffice 回寫的也是這份檔案）
   └─ media/...                    # 示範信件圖片
```

範例 Markdown 檔：

```markdown
---
id: m-xxx
thread_id: t-xxx
folder: inbox
from: Maya Chen <maya@example.com>
to: Alex Lin <alex.lin@webmaila.app>
subject: 季度設計檢討
date: 2026-12-15T08:30:00Z
read: false
starred: true
labels: [work]
---

## 重點

- ...
```

## 測試

```powershell
# 前端：虛擬清單／網格數學、Markdown 郵件格式化等單元測試
corepack pnpm --dir web test

# 型別與 Svelte 檢查
corepack pnpm --dir web check

# 前端建置
corepack pnpm --dir web build

# Rust 後端測試（核心郵件庫 + API 整合測試）
cargo test -p webmail-core -p webmail-server
```

## 設計語彙

暖紙張（`#f6f2ea`）作為工作台底色，深森林綠（`#1e5b48`）建立沉穩的郵件閱讀感，火橘（`#f26b3a`）作為主要行動與未讀提示；標題用 Fraunces 襯線字，介面用 Manrope，數字與程式碼用等寬字。所有列表列高與網格列高固定以支援精準虛擬化；每個捲動容器都有細緻的捲軸樣式與 `prefers-reduced-motion` 尊重。
