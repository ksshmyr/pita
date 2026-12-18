import { useEffect, useMemo, useRef, useState } from 'react'
import {
  addImageToHistory,
  addToHistory,
  DISPLAY_LIMIT,
  formatRelativeTime,
  indexForQuickKey,
  joinForPaste,
  moveSelection,
  quickKeyForIndex,
  searchHistory,
  setSnippetMeta,
  SORT_LABELS,
  SORT_MODES,
  sortHistory,
  togglePin,
  type HistoryItem,
  type SortMode,
} from '../lib/history'
import {
  hideAndPaste,
  hideWindow,
  isTauri,
  readClipboardImage,
  readClipboardText,
  shouldRecord,
  writeClipboardImage,
  writeClipboardText,
} from '../lib/clipboard'
import { checkExcluded, invalidPatterns } from '../lib/exclude'
import './ClipboardHistory.css'

const STORAGE_KEY = 'pita-history'
const SORT_KEY = 'pita-sort-mode'
const PAUSED_KEY = 'pita-paused'
const PATTERNS_KEY = 'pita-exclude-patterns'

function loadHistory(): HistoryItem[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw) as HistoryItem[]
    // 旧形式（pinned/group/note なし）もそのまま読める
    return Array.isArray(parsed) ? parsed.filter((i) => i && typeof i.text === 'string') : []
  } catch {
    return []
  }
}

function loadSortMode(): SortMode {
  const saved = localStorage.getItem(SORT_KEY)
  return SORT_MODES.includes(saved as SortMode) ? (saved as SortMode) : 'recent'
}

/**
 * pita 本体。開いた画面は検索バーとリストだけ（説明文は置かない）。
 * - タイプ即検索、↑↓で選択、Enterでコピーして戻る、Escでクリア/閉じる
 * - Alt+1〜9/a〜z で1キー選択、Ctrl+クリックで複数選択→まとめコピー
 * - Tabで 新しい順/よく使う順/定型文 を切替、Ctrl+Pでピン留め
 * - Ctrl+Shift+Xで監視の一時停止、除外ルールで秘密は記録しない
 */
export default function ClipboardHistory() {
  const [items, setItems] = useState<HistoryItem[]>(loadHistory)
  const [query, setQuery] = useState('')
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [notice, setNotice] = useState('')
  const [sortMode, setSortMode] = useState<SortMode>(loadSortMode)
  const [cursor, setCursor] = useState(0)
  const [paused, setPaused] = useState(() => localStorage.getItem(PAUSED_KEY) === '1')
  const [patternsText, setPatternsText] = useState(
    () => localStorage.getItem(PATTERNS_KEY) ?? '',
  )
  const [showSettings, setShowSettings] = useState(false)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [editGroup, setEditGroup] = useState('')
  const [editNote, setEditNote] = useState('')
  const [now, setNow] = useState(() => Date.now())
  const listRef = useRef<HTMLUListElement>(null)
  const searchRef = useRef<HTMLInputElement>(null)
  const lastSeenRef = useRef<string | null>(null)
  const lastSeenImageRef = useRef<string | null>(null)
  const anchorRef = useRef<number | null>(null)
  const noticeTimer = useRef<number | undefined>(undefined)

  const userPatterns = useMemo(
    () => patternsText.split('\n').map((line) => line.trim()).filter(Boolean),
    [patternsText],
  )
  const badPatterns = useMemo(() => invalidPatterns(userPatterns), [userPatterns])

  // 監視コールバックから最新の設定を読むための参照
  const recordOptionsRef = useRef({ paused, userPatterns })
  useEffect(() => {
    recordOptionsRef.current = { paused, userPatterns }
  }, [paused, userPatterns])

  useEffect(() => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(items))
  }, [items])
  useEffect(() => {
    localStorage.setItem(SORT_KEY, sortMode)
  }, [sortMode])
  useEffect(() => {
    localStorage.setItem(PAUSED_KEY, paused ? '1' : '0')
  }, [paused])
  useEffect(() => {
    localStorage.setItem(PATTERNS_KEY, patternsText)
  }, [patternsText])

  useEffect(() => {
    searchRef.current?.focus()
    const timer = window.setInterval(() => setNow(Date.now()), 60000)
    return () => window.clearInterval(timer)
  }, [])

  const filtered = useMemo(
    () => sortHistory(searchHistory(items, query), sortMode),
    [items, query, sortMode],
  )
  const visible = useMemo(() => filtered.slice(0, DISPLAY_LIMIT), [filtered])
  const pinnedCount = useMemo(() => items.filter((i) => i.pinned).length, [items])

  // OSクリップボード自動監視（Tauri版のみ）。公式プラグインに変更イベントが
  // ないため 500ms ポーリング。重複は addToHistory が吸収し、自分のコピーは
  // lastSeenRef で反響を除く。一時停止と除外ルールもここで効く。
  // Web版は権限上監視できないので貼り付け追加のみ。
  useEffect(() => {
    if (!isTauri()) return
    const timer = window.setInterval(() => {
      readClipboardText()
        .then(async (text) => {
          if (text.trim()) {
            lastSeenImageRef.current = null
            if (shouldRecord(lastSeenRef.current, text, recordOptionsRef.current)) {
              lastSeenRef.current = text
              setItems((prev) => addToHistory(prev, text))
            } else {
              // 除外・一時停止で拾わなかったものも既読にして再判定を避ける
              lastSeenRef.current = text
            }
            return
          }
          // テキストがなければ画像を試す（一時停止中は記録しない）
          if (recordOptionsRef.current.paused) return
          const image = await readClipboardImage()
          if (image.dataUrl !== lastSeenImageRef.current) {
            lastSeenImageRef.current = image.dataUrl
            setItems((prev) => addImageToHistory(prev, image))
          }
        })
        .catch(() => {
          // テキストでも画像でもない内容は読めないことがある。無視する。
        })
    }, 500)
    return () => window.clearInterval(timer)
  }, [])

  useEffect(() => {
    listRef.current
      ?.querySelector('.history-item.cursor')
      ?.scrollIntoView({ block: 'nearest' })
  }, [cursor, visible])

  const flash = (message: string) => {
    setNotice(message)
    window.clearTimeout(noticeTimer.current)
    noticeTimer.current = window.setTimeout(() => setNotice(''), 1800)
  }

  const copyText = async (text: string, message: string) => {
    lastSeenRef.current = text
    await writeClipboardText(text)
    flash(message)
  }

  // 選択したらコピーして隠れ、自動で貼り付ける（既定ON）。
  // Alt併用ではコピーのみで戻る（クリボー式の逆転）。
  const copyAndHide = (item: HistoryItem, autoPaste = true) => {
    const write =
      item.kind === 'image' && item.imageDataUrl
        ? writeClipboardImage(item.imageDataUrl).then(() => {
            lastSeenImageRef.current = item.imageDataUrl ?? null
            flash('コピーしました')
          })
        : copyText(item.text, 'コピーしました')
    void write.then(() => (autoPaste ? hideAndPaste() : hideWindow()))
    setItems((prev) =>
      item.kind === 'image' && item.imageDataUrl
        ? addImageToHistory(prev, {
            dataUrl: item.imageDataUrl,
            width: item.imageWidth ?? 0,
            height: item.imageHeight ?? 0,
          })
        : addToHistory(prev, item.text),
    )
  }

  const handlePaste = (event: React.ClipboardEvent) => {
    const text = event.clipboardData.getData('text')
    if (!text) return
    event.preventDefault()
    if (paused) {
      flash('監視は一時停止中です')
      return
    }
    if (checkExcluded(text, userPatterns).excluded) {
      flash('除外ルールに当たるため記録しませんでした')
      return
    }
    setItems((prev) => addToHistory(prev, text))
    flash('履歴に追加しました')
  }

  const toggleSelected = (item: HistoryItem) => {
    setSelected((prev) => {
      const next = new Set(prev)
      if (next.has(item.id)) next.delete(item.id)
      else next.add(item.id)
      return next
    })
  }

  const handleItemClick = (
    event: React.MouseEvent,
    item: HistoryItem,
    index: number,
  ) => {
    if (event.shiftKey && anchorRef.current !== null) {
      // Shift+クリックで範囲選択（まとめ貼りの強化）
      const [from, to] = [anchorRef.current, index].sort((a, b) => a - b)
      setSelected((prev) => {
        const next = new Set(prev)
        visible.slice(from, to + 1).forEach((i) => next.add(i.id))
        return next
      })
      return
    }
    if (event.ctrlKey || event.metaKey) {
      anchorRef.current = index
      toggleSelected(item)
      return
    }
    copyAndHide(item, !event.altKey)
  }

  const startEditing = (item: HistoryItem) => {
    setEditingId(item.id)
    setEditGroup(item.group ?? '')
    setEditNote(item.note ?? '')
  }

  const saveEditing = () => {
    if (!editingId) return
    setItems((prev) => setSnippetMeta(prev, editingId, { group: editGroup, note: editNote }))
    setEditingId(null)
    flash('定型文に保存しました')
    searchRef.current?.focus()
  }

  const cycleSortMode = () => {
    const next = SORT_MODES[(SORT_MODES.indexOf(sortMode) + 1) % SORT_MODES.length]
    setSortMode(next)
    setCursor(0)
  }

  const handleKeyDown = (event: React.KeyboardEvent) => {
    const inEditor = editingId !== null
    if (event.key === 'Tab' && !inEditor) {
      event.preventDefault()
      cycleSortMode()
    } else if (event.key.toLowerCase() === 'x' && event.ctrlKey && event.shiftKey) {
      event.preventDefault()
      setPaused((prev) => {
        flash(prev ? '監視を再開しました' : '監視を一時停止しました')
        return !prev
      })
    } else if (event.key.toLowerCase() === 'p' && (event.ctrlKey || event.metaKey) && !inEditor) {
      const item = visible[cursor]
      if (item) {
        event.preventDefault()
        setItems((prev) => togglePin(prev, item.id))
        flash(item.pinned ? 'ピン留めを外しました' : '定型文にピン留めしました')
      }
    } else if (event.altKey && event.key === 'Enter' && !inEditor) {
      const item = visible[cursor]
      if (item) {
        event.preventDefault()
        copyAndHide(item, false)
      }
    } else if (event.altKey && !inEditor) {
      const index = indexForQuickKey(event.key)
      const item = index >= 0 ? visible[index] : undefined
      if (item) {
        event.preventDefault()
        copyAndHide(item)
      }
    } else if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && !inEditor) {
      event.preventDefault()
      setCursor((prev) =>
        moveSelection(prev, event.key === 'ArrowDown' ? 1 : -1, visible.length),
      )
    } else if (event.key === 'Enter' && !inEditor) {
      const item = visible[cursor]
      if (item) {
        event.preventDefault()
        copyAndHide(item)
      }
    } else if (event.key === 'Escape') {
      if (inEditor) {
        setEditingId(null)
        searchRef.current?.focus()
      } else if (showSettings) {
        setShowSettings(false)
      } else if (query || selected.size > 0) {
        setQuery('')
        setSelected(new Set())
        setCursor(0)
      } else {
        void hideWindow()
      }
    }
  }

  const emptyMessage =
    sortMode === 'snippets' && pinnedCount === 0
      ? '定型文はまだありません。履歴の行で Ctrl+P か ★ を押すとピン留めできます。'
      : items.length === 0
        ? 'コピーすると、ここに溜まります。'
        : null

  return (
    <section className="clipboard-history" onPaste={handlePaste} onKeyDown={handleKeyDown}>
      <header className="search-bar">
        <span className="search-icon" aria-hidden="true">⌕</span>
        <input
          ref={searchRef}
          className="history-search"
          type="text"
          placeholder="検索（メモ・グループも対象）"
          value={query}
          onChange={(e) => { setQuery(e.target.value); setCursor(0) }}
          aria-label="履歴を検索"
        />
        {query && (
          <button
            type="button"
            className="search-clear"
            onClick={() => { setQuery(''); setCursor(0); searchRef.current?.focus() }}
            aria-label="検索をクリア"
          >
            ×
          </button>
        )}
        <span className="search-count">{filtered.length}件</span>
      </header>

      {showSettings && (
        <div className="settings-panel">
          <label className="settings-row">
            <input
              type="checkbox"
              checked={paused}
              onChange={(e) => setPaused(e.target.checked)}
            />
            監視を一時停止する（Ctrl+Shift+X）
          </label>
          <p className="settings-note">
            パスワードらしい文字列・トークン・秘密鍵・6桁コードは、既定で記録しません。
            追加で除外したいものは、正規表現を1行に1つ書いてください。
          </p>
          <textarea
            className="patterns-input"
            value={patternsText}
            onChange={(e) => setPatternsText(e.target.value)}
            placeholder={'例: ^社外秘\n例: 顧客コード.*'}
            rows={3}
            aria-label="除外パターン（正規表現、1行に1つ）"
          />
          {badPatterns.length > 0 && (
            <p className="settings-warning">
              正規表現として読めない行があります: {badPatterns.join(' / ')}
            </p>
          )}
        </div>
      )}

      {editingId && (
        <div className="snippet-editor">
          <input
            className="snippet-field"
            type="text"
            placeholder="グループ（例: 連絡）"
            value={editGroup}
            onChange={(e) => setEditGroup(e.target.value)}
            aria-label="定型文のグループ"
          />
          <input
            className="snippet-field"
            type="text"
            placeholder="メモ（検索対象）"
            value={editNote}
            onChange={(e) => setEditNote(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Enter') saveEditing() }}
            aria-label="定型文のメモ"
          />
          <button type="button" className="snippet-save" onClick={saveEditing}>
            保存
          </button>
        </div>
      )}

      <ul className="history-list" ref={listRef}>
        {visible.map((item, index) => {
          const showGroupHeader =
            sortMode === 'snippets' &&
            (index === 0 || (visible[index - 1].group ?? '') !== (item.group ?? ''))
          const lines = item.text.split('\n').length
          return (
            <li key={item.id}>
              {showGroupHeader && (
                <div className="group-header">{item.group || 'グループなし'}</div>
              )}
              <div
                className={[
                  'history-item',
                  selected.has(item.id) ? 'selected' : '',
                  index === cursor ? 'cursor' : '',
                  item.pinned ? 'pinned' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                onClick={(e) => handleItemClick(e, item, index)}
                onMouseEnter={() => setCursor(index)}
                title={item.kind === 'image' ? '画像' : item.text}
                role="button"
                tabIndex={-1}
              >
                <span className={`quick-key${query ? ' dim' : ''}`} aria-hidden="true">
                  {quickKeyForIndex(index)}
                </span>
                <span className="item-main">
                  {item.kind === 'image' && item.imageDataUrl ? (
                    <span className="item-image">
                      <img src={item.imageDataUrl} alt="履歴の画像" />
                      <span>
                        画像 {item.imageWidth}×{item.imageHeight}
                      </span>
                    </span>
                  ) : (
                    <span className="item-text">{item.text.split('\n')[0]}</span>
                  )}
                  {(item.note || (item.group && sortMode !== 'snippets')) && (
                    <span className="item-note">
                      {[item.group, item.note].filter(Boolean).join(' · ')}
                    </span>
                  )}
                </span>
                <span className="item-meta">
                  {lines > 1 && <span>{lines}行</span>}
                  <span>{formatRelativeTime(item.copiedAt, now)}</span>
                  {item.useCount > 1 && <span>×{item.useCount}</span>}
                </span>
                <span className="item-actions">
                  <button
                    type="button"
                    className={`pin-button${item.pinned ? ' on' : ''}`}
                    title={item.pinned ? 'ピン留めを外す (Ctrl+P)' : '定型文にピン留め (Ctrl+P)'}
                    aria-label={item.pinned ? 'ピン留めを外す' : '定型文にピン留め'}
                    onClick={(e) => {
                      e.stopPropagation()
                      setItems((prev) => togglePin(prev, item.id))
                    }}
                  >
                    {item.pinned ? '★' : '☆'}
                  </button>
                  <button
                    type="button"
                    className="edit-button"
                    title="グループとメモを編集"
                    aria-label="グループとメモを編集"
                    onClick={(e) => {
                      e.stopPropagation()
                      startEditing(item)
                    }}
                  >
                    ✎
                  </button>
                </span>
                {selected.has(item.id) && (
                  <span className="selected-check" aria-hidden="true">✓</span>
                )}
              </div>
            </li>
          )
        })}
      </ul>

      {visible.length === 0 && (
        <div className="empty-state">
          {query ? (
            <>
              <p>「{query}」に当たるものはありません。</p>
              <p className="empty-hint">Escで検索をクリア</p>
            </>
          ) : (
            <p>{emptyMessage}</p>
          )}
        </div>
      )}

      {selected.size > 0 && (
        <button
          type="button"
          className="history-join"
          onClick={() => {
            const textCount = items.filter(
              (i) => selected.has(i.id) && i.kind !== 'image',
            ).length
            void copyText(
              joinForPaste(items, selected),
              textCount < selected.size
                ? `テキスト${textCount}件をまとめてコピーしました（画像は除く）`
                : `${selected.size}件をまとめてコピーしました`,
            )
            setSelected(new Set())
          }}
        >
          {selected.size}件をまとめてコピー
        </button>
      )}

      <footer className="status-bar">
        <button
          type="button"
          className="status-sort"
          onClick={cycleSortMode}
          title="Tabで切替"
        >
          {SORT_LABELS[sortMode]}
        </button>
        <span className={`status-watch${paused ? ' paused' : ''}`}>
          {paused ? '監視停止中' : isTauri() ? '監視中' : '貼り付けで追加'}
        </span>
        {filtered.length > visible.length && (
          <span className="status-more">上位{visible.length}件を表示</span>
        )}
        <span className="status-hints">
          ↑↓ 選択 · Enter 貼り付け · Alt+Enter コピーのみ · Ctrl/Shift+クリック まとめ選択 · Tab 切替
        </span>
        <button
          type="button"
          className="status-settings"
          onClick={() => setShowSettings((prev) => !prev)}
          aria-label="除外と監視の設定"
          title="除外と監視の設定"
        >
          ⚙
        </button>
      </footer>
      {notice && <div className="history-notice" role="status">{notice}</div>}
    </section>
  )
}
