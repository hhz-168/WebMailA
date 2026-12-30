<div align="center">

<img src="assets/icon.svg" width="96" alt="WebMailA 圖示">

# WebMailA

**快速、自架、把每封郵件都存成 Markdown 的郵件客戶端。**

[English](README.md) · [繁體中文](README.zh-TW.md) · [網站](https://hhz-168.github.io/WebMailA/)

![License: MIT](https://img.shields.io/badge/license-MIT-green)
![Rust](https://img.shields.io/badge/backend-Rust%20%2F%20Axum-orange)
![Svelte](https://img.shields.io/badge/frontend-Svelte%205-red)
![Platforms](https://img.shields.io/badge/runs-Docker%20%7C%20Windows%20%7C%20Linux-blue)

<img src="docs/assets/main.png" width="900" alt="WebMailA 主畫面（示範資料）">

<sub>截圖使用內建示範假資料，非真實信箱。</sub>

</div>

## 為什麼做 WebMailA

多數 Webmail 把郵件鎖在資料庫或雲端帳號裡。WebMailA 把 IMAP 信箱同步成一個你自己擁有的 Markdown 資料夾：一封信一個 `.md` 檔（YAML front matter + Markdown 內文），附件是旁邊的真實檔案。可以 grep、用 Git 備份、餵給自己的工具或 AI——它就是檔案。

郵件庫之上是一套現代三欄介面（Svelte 5 + Rust/Axum），可跑在 Docker 當 Web 版，或用 Tauri v2 打包成 Windows/Linux 桌面版，介面完全相同。

## 亮點

- **Markdown 原生郵件庫**：每封郵件一個 `.md` 檔；原始 HTML 並存作顯示層，Markdown 是搜尋/AI 資料層；附件是真實檔案。
- **真正的 IMAP 同步**：多資料夾同步＋階層樹、IMAP IDLE 推播（新信約 1 秒入庫）＋可設定輪詢間隔的備援（30 秒–10 分鐘，預設 2 分鐘）、UID 增量同步、每夾上限＋往舊補抓。同步是單向拉取，不會自己刪或上傳伺服器郵件。
- **Hotmail / Outlook.com OAuth2**：內建 authorization code + PKCE 流程（個人帳號已停用密碼登入），見 [docs/microsoft-oauth.md](docs/microsoft-oauth.md)。Gmail、Yahoo、iCloud、QQ、163/126、263 等 preset，應用程式密碼/授權碼要求在介面明示。
- **會話 / 逐封切換**：Gmail 式對話合併，或切成每封一列。
- **搜尋看得見命中**：運算子（`from:`、`subject:`、`tag:`、`is:unread`、`has:attachment`…）、每封命中次數（主旨/寄件人/內文分計）、內文高亮＋上一處/下一處導覽，HTML 與 Markdown 檢視都支援。
- **標籤跟著走**：自訂標籤＋顏色，伺服器支援時以 IMAP keyword 同步（Outlook 不支援則本機保存，介面會明示）。
- **Outlook 式閱讀器**：緊湊標頭、附件 chip 在內文上方、遠端圖片預設封鎖＋信任寄件人、加密 PDF 密碼預覽、行事曆邀請卡＋RSVP、SPF/DKIM/DMARC 徽章。
- **OnlyOffice 線上編輯（選配）**：透過獨立的 [onlyoffice-lite](https://github.com/hhz-168/onlyoffice-lite) 服務在瀏覽器編輯 Office 附件，存檔寫回郵件庫原檔。
- **多大都快**：虛擬清單/格狀（DOM 只有可視列）、鍵盤流、指令面板、8 種主題＋跟隨系統、一般/緊湊密度、通知中心。
- **12 種介面語言**：繁體中文、简体中文、English、日本語、한국어、ไทย、Tiếng Việt、Deutsch、Français、Español、Italiano、Bahasa Indonesia。預設跟隨瀏覽器語言，設定 → 外觀與閱讀可即時切換（記在本機、其他分頁同步）；字典依語言 lazy load，首載只帶目前語言。
- **工具列/側欄 icon 語意色**：icon 依動作上色——回覆紫、封存綠、刪除紅、垃圾郵件橘、星號金……淺色/深色主題各有對應色盤，動作一眼可辨。

<img src="docs/assets/search-highlight.png" width="900" alt="搜尋命中次數與內文高亮">

<img src="docs/assets/settings-themes.png" width="900" alt="設定頁主題與顯示選項">

<img src="docs/assets/single-mode.png" width="900" alt="逐封模式列表">

## 快速開始

### Docker（Web 版）

```bash
docker build -t webmaila:local .
docker run --rm -p 127.0.0.1:8080:8080 -v webmaila-data:/data webmaila:local
```

開啟 <http://127.0.0.1:8080>。第一次啟動會產生示範信件，可先逛再連帳號。Docker Compose＋OnlyOffice 的完整說明見 `docker-compose.yml` 與下方「OnlyOffice」段。

> ⚠️ API **沒有身分驗證**（單人、本機優先設計）。埠請綁 `127.0.0.1`，或放在有驗證的反向代理後面，不要直接暴露到網際網路。區網存取需同時改 ports 綁定與 `WEBMAIL_ALLOWED_HOSTS`（Host 允許清單，不是驗證），僅限可信區網。

### 本機開發

```powershell
# 後端（http://127.0.0.1:8080）
cargo run -p webmail-server

# 前端開發伺服器（http://127.0.0.1:1420，/api 代理到後端）
corepack pnpm --dir web dev
```

### 桌面版（Tauri v2）

```powershell
corepack pnpm --dir web tauri dev
```

### Docker Compose + OnlyOffice

OnlyOffice 是獨立共用服務（同層 `../onlyoffice-lite` 專案），先啟動它再啟動 WebMailA：

```powershell
cd ..\onlyoffice-lite
copy .env.example .env   # 確認 ONLYOFFICE_JWT_SECRET
docker compose up -d --build

cd ..\WebMailA
copy .env.example .env   # ONLYOFFICE_JWT_SECRET 與上者相同
docker compose up -d --build
```

- WebMailA：<http://localhost:8080>
- OnlyOffice：<http://localhost:8082>（由 WebMailA 內嵌使用）

未設定 OnlyOffice 時郵件功能完整可用，Office 附件提供下載。

## 連接你的信箱

設定 → 帳號，選 preset（或自訂），填地址與憑證，測試連線成功後勾選要同步的資料夾。Hotmail/Outlook.com 依 [docs/microsoft-oauth.md](docs/microsoft-oauth.md) 做一次 Microsoft 應用程式註冊，再點「使用 Microsoft 帳號登入」。

注意：

- Gmail/Yahoo/iCloud 需**應用程式密碼**；QQ/163/126/263 需開啟 IMAP/SMTP 並用**授權碼**，preset 介面有說明。
- Microsoft 365 **企業**帳號尚不支援（需租用戶 OAuth2）。
- Token/密碼只存在本機 `data/settings.json`（Windows 以 DPAPI 加密），API 不回傳。

## 資料格式

```
data/
└─ vault/
   ├─ mail/<folder>/<email-id>.md   # YAML front matter + Markdown 內文
   ├─ html/<email-id>.html          # 原始 HTML（顯示層）
   └─ attachments/<email-id>/...    # 原始附件檔案
```

備份請整包備份 `data/`。不要手改 `.md` 的 front matter；`index.json` 損壞時程式可從 vault 重建。

## 測試

```powershell
cargo test -p webmail-core -p webmail-server
corepack pnpm --dir web test
corepack pnpm --dir web check
```

## 授權

[MIT](LICENSE) © HAO FU TECHNOLOGY CO., LTD.
