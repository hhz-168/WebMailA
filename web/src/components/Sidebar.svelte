<script lang="ts">
  import {
    Archive,
    AtSign,
    Copy,
    Database,
    FilePen,
    Image as ImageIcon,
    Inbox,
    Send,
    ShieldAlert,
    SquarePen,
    Star,
    Trash2,
    Zap
  } from '@lucide/svelte'
  import type { AppInfo, FolderInfo, LabelInfo, ThreadView } from '@/lib/types'
  import { perfStats } from '@/lib/stats.svelte'
  import { copyText } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'

  interface Props {
    folders: FolderInfo[]
    labels: LabelInfo[]
    appInfo: AppInfo
    activeFolder: string
    activeLabel: string | null
    open: boolean
    onSelectFolder: (folder: string) => void
    onSelectLabel: (label: string) => void
    onCompose: () => void
    onClose: () => void
  }

  let { folders, labels, appInfo, activeFolder, activeLabel, open, onSelectFolder, onSelectLabel, onCompose, onClose }: Props =
    $props()

  interface FolderRow {
    id: string
    label: string
    icon: typeof Inbox
    hint: string
    count: number
    countKind: 'unread' | 'total' | 'none'
  }

  const FOLDER_ICONS: Record<string, typeof Inbox> = {
    inbox: Inbox,
    starred: Star,
    sent: Send,
    drafts: FilePen,
    archive: Archive,
    junk: ShieldAlert,
    trash: Trash2
  }

  const folderRows = $derived<FolderRow[]>(
    ['inbox', 'starred', 'sent', 'drafts', 'archive', 'junk', 'trash'].map((id) => {
      const info = folders.find((f) => f.id === id)
      const unread = info?.unread ?? 0
      const total = info?.total ?? 0
      if (id === 'drafts') {
        return {
          id,
          label: '草稿',
          icon: FOLDER_ICONS[id],
          hint: `${total} 封草稿`,
          count: total,
          countKind: total > 0 ? 'total' : 'none'
        }
      }
      return {
        id,
        label:
          id === 'inbox'
            ? '收件匣'
            : id === 'starred'
              ? '已加星號'
              : id === 'sent'
                ? '已寄出'
                : id === 'archive'
                  ? '封存'
                  : id === 'junk'
                    ? '垃圾郵件'
                    : '垃圾桶',
        icon: FOLDER_ICONS[id],
        hint: id === 'inbox' ? `${unread} 封未讀` : `${unread} 封未讀 · 共 ${total} 封`,
        count: unread,
        countKind: unread > 0 ? 'unread' : 'none'
      }
    })
  )

  let copied = $state(false)

  async function copyVaultPath() {
    const ok = await copyText(appInfo.vaultDir)
    if (ok) {
      copied = true
      pushToast('已複製 Markdown 郵件庫路徑', 'success', appInfo.vaultDir)
      setTimeout(() => (copied = false), 1600)
    } else {
      pushToast('無法存取剪貼簿', 'error')
    }
  }

  function pickFolder(id: string) {
    onSelectFolder(id)
    onClose()
  }

  function pickLabel(id: string) {
    onSelectLabel(id)
    onClose()
  }
</script>

<aside class="sidebar" class:open aria-label="郵件資料夾與標籤">
  <div class="sidebar-glow" aria-hidden="true"></div>

  <div class="sidebar-top">
    <button class="compose-btn" onclick={onCompose} title="撰寫新郵件 (C)">
      <span class="compose-icon"><SquarePen size={17} strokeWidth={2.2} /></span>
      <span class="compose-label">新增郵件</span>
      <span class="kbd kbd-dark compose-kbd">C</span>
    </button>
  </div>

  <nav class="sidebar-scroll scroll-dark scroll-area" aria-label="資料夾">
    <div class="side-section-label">信箱</div>
    <ul class="nav-list">
      {#each folderRows as row (row.id)}
        {@const Icon = row.icon}
        {@const active = !activeLabel && activeFolder === row.id}
        <li>
          <button
            class="nav-item"
            class:active
            onclick={() => pickFolder(row.id)}
            title={row.hint}
            aria-current={active ? 'page' : undefined}
          >
            <Icon size={17} strokeWidth={active ? 2.25 : 1.9} class="nav-icon" />
            <span class="nav-label">{row.label}</span>
            {#if row.countKind !== 'none'}
              <span class="nav-count" class:total={row.countKind === 'total'}>{row.count}</span>
            {/if}
          </button>
        </li>
      {/each}
    </ul>

    <div class="side-divider"></div>

    <div class="side-section-head">
      <span class="side-section-label">標籤</span>
      <span class="side-section-meta">{labels.length} 個</span>
    </div>
    <ul class="nav-list labels-list">
      {#each labels as label (label.id)}
        {@const active = activeLabel === label.id}
        <li>
          <button
            class="nav-item label-item"
            class:active
            onclick={() => pickLabel(label.id)}
            title={`${label.name}：${label.unread} 封未讀 / 共 ${label.total} 封`}
            aria-current={active ? 'page' : undefined}
          >
            <span class="label-dot" style:background={label.color}></span>
            <span class="nav-label">{label.name}</span>
            {#if label.unread > 0}
              <span class="nav-count">{label.unread}</span>
            {:else if label.total > 0}
              <span class="label-total">{label.total}</span>
            {/if}
          </button>
        </li>
      {/each}
    </ul>

    <div class="side-divider"></div>

    <div class="side-note">
      <div class="side-note-row">
        <AtSign size={13} />
        <span>每封郵件都是一個 Markdown 檔</span>
      </div>
      <p>郵件、附件與修改紀錄都留在你的硬碟裡，隨時可以用任何編輯器打開，也能用 Git 備份。</p>
    </div>
  </nav>

  <div class="vault-card">
    <div class="vault-head">
      <span class="vault-icon"><Database size={15} strokeWidth={2} /></span>
      <div class="vault-title">
        <strong>Markdown 郵件庫</strong>
        <span>{appInfo.demo ? '示範資料 · 可自由操作' : '本機資料庫'}</span>
      </div>
    </div>
    <button class="vault-path" onclick={copyVaultPath} title={`點擊複製路徑：${appInfo.vaultDir}`}>
      <span class="vault-path-text">{appInfo.vaultDir}</span>
      <span class="vault-copy" class:copied aria-hidden="true">{copied ? '✓' : ''}<Copy size={12} /></span>
    </button>
    <div class="vault-stats">
      <span class="vault-stat" title="虛擬化清單：只有目前視窗內的項目會出現在 DOM 中">
        <Zap size={12} />
        僅渲染 {perfStats.renderedItems}/{perfStats.totalItems} 封
      </span>
      <span class="vault-stat" title="圖片只在進入可視區域時才向伺服器載入">
        <ImageIcon size={12} />
        載入 {perfStats.loadedImages} 張圖
      </span>
    </div>
  </div>
</aside>

<style>
  .sidebar {
    position: relative;
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
    color: #f4eee2;
    background: linear-gradient(178deg, #183026 0%, #11241c 46%, #0c1a14 100%);
    overflow: hidden;
    isolation: isolate;
  }

  .sidebar-glow {
    position: absolute;
    inset: 0;
    pointer-events: none;
    z-index: -1;
    background:
      radial-gradient(320px 220px at 8% 0%, rgba(60, 139, 114, 0.36), transparent 70%),
      radial-gradient(280px 260px at 100% 86%, rgba(242, 107, 58, 0.16), transparent 72%);
  }

  .sidebar-glow::after {
    content: '';
    position: absolute;
    inset: 0;
    opacity: 0.35;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='140' height='140'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.85' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)' opacity='0.08'/%3E%3C/svg%3E");
  }

  .sidebar-top {
    padding: 16px 14px 10px;
    flex: none;
  }

  .compose-btn {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 48px;
    padding: 0 12px 0 10px;
    border-radius: 16px;
    color: #fffaf3;
    background: linear-gradient(180deg, #f67b4d 0%, #f26b3a 52%, #e45a2b 100%);
    box-shadow:
      0 16px 30px -14px rgba(226, 92, 42, 0.8),
      0 2px 0 rgba(255, 255, 255, 0.24) inset,
      0 -2px 0 rgba(120, 38, 10, 0.22) inset;
    transition:
      transform 0.18s var(--ease),
      filter 0.18s var(--ease),
      box-shadow 0.18s var(--ease);
  }

  .compose-btn:hover {
    filter: brightness(1.05) saturate(1.04);
    transform: translateY(-1px);
    box-shadow:
      0 20px 34px -14px rgba(226, 92, 42, 0.86),
      0 2px 0 rgba(255, 255, 255, 0.26) inset;
  }

  .compose-btn:active {
    transform: translateY(0) scale(0.992);
  }

  .compose-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.16);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.12);
  }

  .compose-label {
    font-size: 14px;
    font-weight: 750;
    letter-spacing: 0.01em;
  }

  .compose-kbd {
    margin-left: auto;
  }

  .sidebar-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 6px 12px 12px;
  }

  .side-section-label {
    padding: 6px 10px;
    font-size: 10.5px;
    font-weight: 750;
    letter-spacing: 0.13em;
    text-transform: uppercase;
    color: rgba(244, 238, 226, 0.42);
  }

  .side-section-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
  }

  .side-section-meta {
    font-size: 10.5px;
    font-weight: 650;
    color: rgba(244, 238, 226, 0.34);
    padding-right: 10px;
  }

  .nav-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .nav-item {
    position: relative;
    display: flex;
    align-items: center;
    gap: 11px;
    width: 100%;
    height: 38px;
    padding: 0 10px;
    border-radius: 11px;
    color: rgba(244, 238, 226, 0.74);
    font-size: 13.5px;
    font-weight: 600;
    letter-spacing: 0.005em;
    text-align: left;
    transition:
      background-color 0.16s var(--ease),
      color 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .nav-item:hover {
    background: rgba(255, 255, 255, 0.075);
    color: #fffaf0;
  }

  .nav-item:active {
    transform: scale(0.992);
  }

  .nav-item.active {
    background: linear-gradient(180deg, #fbf7ee 0%, #f1eadc 100%);
    color: #16281f;
    font-weight: 750;
    box-shadow:
      0 10px 20px -12px rgba(0, 0, 0, 0.55),
      inset 0 1px 0 rgba(255, 255, 255, 0.8);
  }

  .nav-item.active::before {
    content: '';
    position: absolute;
    left: -12px;
    top: 50%;
    width: 3px;
    height: 18px;
    border-radius: 0 3px 3px 0;
    background: var(--ember);
    transform: translateY(-50%);
    box-shadow: 0 0 12px rgba(242, 107, 58, 0.8);
  }

  .nav-icon {
    flex: none;
    opacity: 0.82;
  }

  .nav-item.active .nav-icon {
    opacity: 1;
    color: var(--forest);
  }

  .nav-label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .nav-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 22px;
    height: 20px;
    padding: 0 6px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 750;
    font-variant-numeric: tabular-nums;
    color: #ffd7c4;
    background: rgba(242, 107, 58, 0.2);
  }

  .nav-count.total {
    color: rgba(255, 244, 230, 0.78);
    background: rgba(255, 255, 255, 0.1);
  }

  .nav-item.active .nav-count {
    color: #fff8ef;
    background: var(--ember);
  }

  .nav-item.active .nav-count.total {
    color: var(--ink-2);
    background: rgba(20, 33, 26, 0.09);
  }

  .label-dot {
    width: 9px;
    height: 9px;
    margin: 0 4px;
    flex: none;
    border-radius: 50%;
    box-shadow: 0 0 0 3px rgba(255, 255, 255, 0.06);
  }

  .label-item {
    gap: 9px;
  }

  .label-total {
    font-size: 11px;
    font-weight: 650;
    color: rgba(244, 238, 226, 0.38);
    font-variant-numeric: tabular-nums;
  }

  .nav-item.active .label-total {
    color: var(--muted);
  }

  .side-divider {
    height: 1px;
    margin: 12px 10px;
    background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.11) 14%, rgba(255, 255, 255, 0.11) 86%, transparent);
  }

  .side-note {
    margin: 2px 8px 0;
    padding: 13px 13px 12px;
    border-radius: 14px;
    background: rgba(255, 255, 255, 0.045);
    border: 1px solid rgba(255, 255, 255, 0.07);
  }

  .side-note-row {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 11.5px;
    font-weight: 750;
    color: rgba(255, 246, 234, 0.88);
    letter-spacing: 0.01em;
  }

  .side-note p {
    margin: 7px 0 0;
    font-size: 11px;
    line-height: 1.65;
    color: rgba(244, 238, 226, 0.48);
  }

  .vault-card {
    flex: none;
    margin: 4px 12px 12px;
    padding: 12px 12px 11px;
    border-radius: 16px;
    background: rgba(255, 255, 255, 0.07);
    border: 1px solid rgba(255, 255, 255, 0.1);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.08);
    backdrop-filter: blur(10px);
  }

  .vault-head {
    display: flex;
    align-items: center;
    gap: 9px;
  }

  .vault-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    flex: none;
    border-radius: 9px;
    color: #ffd8c2;
    background: rgba(242, 107, 58, 0.2);
    box-shadow: inset 0 0 0 1px rgba(242, 107, 58, 0.24);
  }

  .vault-title {
    display: flex;
    flex-direction: column;
    line-height: 1.25;
    min-width: 0;
  }

  .vault-title strong {
    font-size: 12px;
    font-weight: 750;
    color: #fff7ea;
  }

  .vault-title span {
    font-size: 10.5px;
    color: rgba(244, 238, 226, 0.45);
  }

  .vault-path {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    margin-top: 9px;
    padding: 6px 8px;
    border-radius: 9px;
    background: rgba(0, 0, 0, 0.22);
    border: 1px solid rgba(255, 255, 255, 0.06);
    text-align: left;
    transition:
      background-color 0.15s var(--ease),
      border-color 0.15s var(--ease);
  }

  .vault-path:hover {
    background: rgba(0, 0, 0, 0.34);
    border-color: rgba(255, 255, 255, 0.14);
  }

  .vault-path-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 10px;
    color: rgba(244, 238, 226, 0.6);
    direction: rtl;
    text-align: left;
  }

  .vault-copy {
    display: inline-flex;
    align-items: center;
    flex: none;
    color: rgba(244, 238, 226, 0.45);
    font-size: 10px;
    gap: 1px;
  }

  .vault-copy.copied {
    color: #9be0bf;
  }

  .vault-stats {
    display: flex;
    flex-wrap: wrap;
    gap: 5px 10px;
    margin-top: 9px;
  }

  .vault-stat {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 10.5px;
    font-weight: 650;
    font-variant-numeric: tabular-nums;
    color: rgba(244, 238, 226, 0.56);
    cursor: default;
  }

  .vault-stat :global(svg) {
    color: var(--ember);
    opacity: 0.9;
  }

  @media (max-width: 980px) {
    .sidebar {
      position: fixed;
      z-index: 45;
      top: var(--topbar-h);
      bottom: 0;
      left: 0;
      width: min(292px, 86vw);
      height: auto;
      transform: translateX(-104%);
      transition: transform 0.28s var(--ease-out);
      box-shadow: 26px 0 60px -24px rgba(5, 16, 11, 0.6);
    }

    .sidebar.open {
      transform: translateX(0);
    }
  }

  @media (max-width: 720px) {
    .sidebar {
      top: 60px;
    }
  }
</style>
