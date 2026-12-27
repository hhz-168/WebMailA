# Microsoft OAuth2 登入（Hotmail / Outlook.com 個人帳號）

個人 Hotmail / Outlook.com 帳號已停用 IMAP/SMTP 的密碼與應用程式密碼登入，
必須使用 OAuth2。WebMailA 已內建完整流程（authorization code + PKCE），
你只需要先在 Microsoft Entra 註冊一個自己的應用程式，把
Application (client) ID 貼回 WebMailA 即可，不需要 client secret。

## 1. 在 Microsoft Entra 註冊應用程式

1. 開啟 <https://portal.azure.com>，用你的 Hotmail / Outlook.com 帳號登入。
2. 搜尋並進入 **Microsoft Entra ID** → **App registrations**（應用程式註冊）
   → **New registration**（新增註冊）。
3. 名稱填 `WebMailA`（任意）。
4. **Supported account types** 選
   **Accounts in any organizational directory and personal Microsoft accounts**
   （或只含 personal Microsoft accounts 的選項）——必須包含個人帳號，
   否則 Hotmail 無法登入。
5. **Redirect URI**：平台選 **Public client/native (mobile & desktop)**，
   URI 填：

   ```
   http://localhost:8091/api/oauth/microsoft/callback
   ```

   （若你的 WebMailA 不是跑在 8091 埠，把 8091 換成實際埠號；
   必須與 WebMailA 設定頁登入時使用的位址完全一致。）
6. 按 **Register** 完成註冊。
7. 進入該應用程式的 **Authentication** 頁，確認
   **Allow public client flows** 為 **Yes**（public client / PKCE 流程需要）。
8. 進入 **API permissions** → **Add a permission** →
   **Microsoft Graph** → **Delegated permissions**，加入以下三項
   （搜尋名稱勾選即可）：

   - `IMAP.AccessAsUser.All`
   - `SMTP.Send`
   - `offline_access`

   （`openid`、`email`、`profile` 由登入流程自動請求，不必另外加。）
9. 回到應用程式 **Overview** 頁，複製 **Application (client) ID**。

## 2. 在 Outlook.com 開啟 IMAP 存取

1. 開啟 <https://outlook.live.com> → 設定（齒輪）→ **郵件** →
   **同步電子郵件**（Forwarding and IMAP）。
2. 確認 **讓裝置和應用程式使用 IMAP**（Let devices and apps use IMAP）
   已開啟並儲存。

## 3. 在 WebMailA 登入

1. 開啟 WebMailA → **帳號與郵件伺服器**設定。
2. 電子郵件地址填你的 Hotmail / Outlook.com 地址。
3. 點快速填入 **Outlook.com / Hotmail（個人）**（會自動帶入
   IMAP `outlook.office365.com:993` SSL/TLS、SMTP
   `smtp-mail.outlook.com:587` STARTTLS，並切換登入方式為
   Microsoft OAuth2）。
4. 把步驟 1 複製的 Application (client) ID 貼入
   **Microsoft 應用程式（client）ID** 欄位。
5. 點 **使用 Microsoft 帳號登入**，在開啟的 Microsoft 頁面登入
   **同一個**帳號並同意授權。
6. 瀏覽器會回到 WebMailA 的結果頁顯示成功/失敗；設定頁狀態會自動
   更新為「已連結」。之後 access token 過期會自動更新（refresh token
   輪替），不需要重複登入。

登入的 Microsoft 帳號必須與設定填寫的電子郵件一致，否則會拒絕儲存授權。

## Token 儲存與安全

- Refresh / access token 只存在本機 `data/settings.json`，API 絕不回傳。
- Windows 上 token 以 DPAPI（目前使用者範圍）加密後才寫入檔案：
  把 settings.json 或其備份複製到其他電腦/使用者，token 無法解密，
  WebMailA 會要求重新登入。其他平台（macOS/Linux/Docker）token 為
  明文儲存（檔案權限 600），請把 settings.json 及其任何備份視為
  機密檔案，不要上傳或分享。
- Client ID 不是秘密（public client + PKCE），不需要也不要建立
  client secret。
- **解除授權**（設定頁按鈕）只清除本機 token。Microsoft 個人帳號
  沒有提供撤銷端點；若要完全撤銷同意，請到 Microsoft 帳號
  「隱私權 → 應用程式與服務」移除此應用程式。
- 授權被撤銷或 refresh token 過期時，WebMailA 會顯示
  「授權已過期或被撤銷，請重新登入」，重新點登入即可。

## 疑難排解

- **AADSTS50011（redirect URI 不符）**：Entra 註冊的 redirect URI
  必須與 `http://localhost:<埠號>/api/oauth/microsoft/callback`
  完全一致（注意是 `localhost` 不是 `127.0.0.1`）。
- **AADSTS700016 / 找不到應用程式**：client ID 貼錯，或註冊時
  Supported account types 沒有包含個人帳號。
- **授權成功但 IMAP 連線測試失敗**：多半是 Outlook.com 未開啟 IMAP
  存取（步驟 2），或 API permissions 少了 `IMAP.AccessAsUser.All` /
  `SMTP.Send`。修正後重新登入。
- **桌面版（Tauri）**：內嵌後端使用隨機埠，redirect URI 的埠號需與
  當次啟動的埠一致；建議以 Web 版（固定 8091）完成登入。
