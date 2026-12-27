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
├─ docker-compose.yml   # WebMailA（連到獨立的 onlyoffice-lite 容器）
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

### 3. Docker Compose（Web + 獨立的 OnlyOffice 容器）

OnlyOffice 是可獨立部署、可被多個容器共用的服務；它位於獨立的 `onlyoffice-lite` 專案（與本專案同層的 `../onlyoffice-lite`）。請先啟動它，再啟動 WebMailA：

```powershell
# 1. 獨立的 onlyoffice-lite 專案（建置並建立共用網路 onlyoffice-net）
cd ..\onlyoffice-lite
copy .env.example .env   # 第一次：確認 ONLYOFFICE_JWT_SECRET
docker compose up -d --build

# 2. WebMailA（加入 external 網路 onlyoffice-net）
cd ..\WebMailA
copy .env.example .env    # 確認 ONLYOFFICE_JWT_SECRET 與 ../onlyoffice-lite/.env 相同
docker compose up -d --build
```

- WebMailA：<http://localhost:8080>
- OnlyOffice Document Server：<http://localhost:8082>（由 WebMailA 內嵌使用，其他容器也可共用）

`onlyoffice-lite` 是一個獨立的輕量實作專案（位於 `../onlyoffice-lite`）：單一 Rust 程序 + 官方 OnlyOffice 前端與 C++ `x2t` 轉換核心，文件狀態全程留在記憶體，不需要 PostgreSQL／RabbitMQ／Redis，映像約 1.12 GB、閒置約 4 MiB 記憶體、啟動不到 1 秒。第一次 `--build` 需從官方 donor image 擷取前端與 `x2t` 並預產生字型／主題（約數分鐘，之後重用映像）；容器啟動後等 `http://localhost:8082/healthcheck` 回 `true`，在信件中點 Office 附件即可線上編輯。編輯器強制儲存或關閉時，服務會回呼 WebMailA，把更新後的檔案寫回附件，Markdown 記錄也會同步更新。

#### 其他容器共用同一個 OnlyOffice

`onlyoffice-lite` 專案的 `docker-compose.yml` 會建立固定名稱的 Docker 網路 `onlyoffice-net` 與容器 `onlyoffice-lite`。其他專案只要：

```yaml
services:
  my-app:
    networks:
      - onlyoffice-net
    environment:
      # 容器之間用此位址；瀏覽器端用 http://localhost:8082（或你的對外網址）
      ONLYOFFICE_INTERNAL_URL: http://onlyoffice-lite

networks:
  onlyoffice-net:
    external: true
```

- 整合端必須用與 `../onlyoffice-lite/.env` 相同的 `ONLYOFFICE_JWT_SECRET`；若各容器想用不同 secret，把它們以逗號加入共用實例的 `OO_LITE_JWT_SECRETS`。
- `document.key` 請各整合端加前綴保持全域唯一。
- 詳細說明與 `OO_LITE_ALLOW_FETCH_HOSTS` 等設定見 `../onlyoffice-lite/README.md`；完整的跨專案整合步驟（Compose、JWT 簽章 config、callback 實作）見 `../onlyoffice-lite/INTEGRATION.md`。

> 想對照原始 `onlyoffice/documentserver` 的資源與效能數據，請見 `../onlyoffice-lite/README.md`。

#### 區網存取（預設不開放，請先讀完本段）

WebMailA 的 API **沒有身分驗證**：任何能連到該埠的人都能讀寫整個郵件庫。因此 `docker-compose.yml` 預設只把埠綁在 `127.0.0.1`（`127.0.0.1:${WEBMAIL_PORT:-8080}:8080`），區網其他裝置連不進來，這是刻意的安全預設。

若確定要在區網其他裝置使用，必須同時完成以下設定，且**僅限可信區網**（家中網路、且你信任連上該網路的每一台裝置），或放在**有身分驗證的反向代理**（例如 Caddy／nginx + Basic Auth、Cloudflare Access）後面；不要直接把埠暴露到網際網路：

1. 把 `docker-compose.yml` 的 ports 改為 `"0.0.0.0:${WEBMAIL_PORT:-8080}:8080"`（或綁你區網網卡的 IP）。
2. 在 `.env` 設定 `WEBMAIL_ALLOWED_HOSTS=<你的電腦區網 IP 或主機名>`（逗號分隔可多個）。這是 Host 允許清單、不是身分驗證；沒設的話區網請求會被 403 拒絕，設了也只是允許該 Host 連入，任何連得到埠的人仍可讀寫郵件。
3. 在兩個 `.env` 把 `WEBMAIL_PUBLIC_URL` 與 `ONLYOFFICE_PUBLIC_URL` 改成 `http://<你的電腦 IP>:8080`／`:8082`，並確認防火牆只放行區網來源。OnlyOffice 的 8082 埠同理：檢查 `../onlyoffice-lite/docker-compose.yml` 的 ports 是否也綁 `127.0.0.1`，要區網使用 Office 編輯時才一併放寬。

> 專案結構：WebMailA（本專案）與 `onlyoffice-lite`（獨立共用服務）各自是獨立的 Git 專案，位於同層目錄。`onlyoffice-lite` 的 `.env`、`target/` 與 `WebMailA` 的 `.env`、`data/`、`target/`、`web/node_modules/`、`web/dist/` 都已列入 `.gitignore`，不會進版控。

#### 只建置 WebMailA 映像（不啟動 OnlyOffice）

```powershell
docker build -t webmaila:local .
docker run --rm -p 127.0.0.1:8080:8080 -v webmaila-data:/data webmaila:local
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
| `WEBMAIL_HOST` | 伺服器綁定位址（預設 `127.0.0.1`；Docker 內為 `0.0.0.0`，由 compose 的埠映射決定暴露範圍）。API 無身分驗證，綁非 loopback 前請讀「區網存取」 | `127.0.0.1` |
| `WEBMAIL_ALLOWED_HOSTS` | localhost 以外允許的 Host（逗號分隔）。區網／反向代理存取必填；這是 Host 允許清單，不是身分驗證 | `192.168.1.10,mail.example.com` |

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

> `.md` 檔是程式產出的郵件庫格式，**請勿在外部直接編輯**（front matter 被改壞會讓該封信在重建 index 時被略過，內文與 index 的 snippet 也會不一致）。要備份請整包備份 `data/`。若 `index.json` 與其 `.bak` 都損壞、程式拒絕啟動，可用 `WEBMAIL_REBUILD_INDEX=1` 啟動一次：程式會先把損壞的 index 改名保留，再從 vault 的 `.md` front matter 重建 index（標籤定義名稱可能退回 id、伺服器資料夾清單需重新同步發現）；平時也可用 `POST /api/vault/rebuild-index`（需 `{"confirm":true}`，重建前會備份目前 index）。啟動時掃描到的孤兒 `.md`、補回的缺失 `.md` 與缺失附件數會顯示在介面上方警告條與 `/api/health` 的 `vaultHealth`，不會靜默忽略。內文只存在 vault `.md`：`index.json`（格式 v2）只存 metadata 與 snippet，讀信/搜尋內文時才載入 `.md`（搜尋有記憶體快取）。舊版 v1 index（內文在 index 內）會在啟動時自動遷移：先備份為 `index.json.pre-v2-<時間戳>`，確認每封內文都在 `.md` 後才改寫 index；遷移失敗不動原 index，下次啟動重試。舊版程式讀到 v2 index 會明確拒絕啟動（版本不受支援），不會把內文讀成空的；要回滾請還原 `index.json.pre-v2-<時間戳>` 並用舊版程式，或直接用新版程式重新遷移。.md 缺失代表該封內文遺失（index 無法補回），程式會寫入佔位 `.md` 並在警告條明示；同步郵件可下載 .eml 找回原文。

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

## Hotmail / Outlook.com（Microsoft OAuth2）

個人 Hotmail / Outlook.com 已停用密碼與應用程式密碼的 IMAP/SMTP 登入，必須使用 OAuth2。WebMailA 內建 authorization code + PKCE 流程：在 Microsoft Entra 註冊應用程式（personal accounts、public client/native、redirect URI `http://localhost:8091/api/oauth/microsoft/callback`、API permissions 加 `IMAP.AccessAsUser.All` / `SMTP.Send` / `offline_access`），把 Application (client) ID 貼入設定頁的 Microsoft OAuth2 欄位，點「使用 Microsoft 帳號登入」即可。完整步驟與疑難排解見 [docs/microsoft-oauth.md](docs/microsoft-oauth.md)。

Token 只存在本機 `data/settings.json`（Windows 以 DPAPI 加密；其他平台明文、權限 600），API 不回傳 token；備份或複製 settings.json 請視為機密。解除授權只清除本機 token，完全撤銷同意需到 Microsoft 帳號「隱私權 → 應用程式與服務」移除應用程式。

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
