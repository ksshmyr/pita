import { useEffect, useMemo, useRef, useState } from 'react'
import {
  addToHistory,
  joinForPaste,
  moveSelection,
  searchHistory,
  sortHistory,
  type HistoryItem,
  type SortMode,
} from '../lib/history'
import {
  hideWindow,
  isTauri,
  readClipboardText,
  shouldRecord,
  writeClipboardText,
} from '../lib/clipboard'
import './ClipboardHistory.css'

const STORAGE_KEY = 'pita-history'
const SORT_KEY = 'pita-sort-mode'

function loadHistory(): HistoryItem[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    return raw ? (JSON.parse(raw) as HistoryItem[]) : []
  } catch {
    return []
  }
}

/**
 * pita の第一歩: 履歴リストだけの表UI。
 * - クリックでコピー
 * - そのままタイプすると検索
 * - Ctrl+クリックで複数選択し、まとめてコピー
 * - ↑↓で選択、Enterでコピー、Escで検索クリア
 * - 新しい順 / よく使う順 の切り替え
 */
export default function ClipboardHistory() {
  const [items, setItems] = useState<HistoryItem[]>(loadHistory)
  const [query, setQuery] = useState('')
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [notice, setNotice] = useState('')
  const [sortMode, setSortMode] = useState<SortMode>(() =>
    localStorage.getItem(SORT_KEY) === 'frequent' ? 'frequent' : 'recent',
  )
  const [cursor, setCursor] = useState(0)
  const listRef = useRef<HTMLUListElement>(null)
  const lastSeenRef = useRef<string | null>(null)

  useEffect(() => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(items))
  }, [items])

  const visible = useMemo(
    () => sortHistory(searchHistory(items, query), sortMode),
    [items, query, sortMode],
  )

  useEffect(() => {
    localStorage.setItem(SORT_KEY, sortMode)
  }, [sortMode])

  // OSクリップボード自動監視（Tauri版のみ）。公式プラグインに変更イベントが
  // ないため 500ms ポーリング。重複は addToHistory が吸収し、自分のコピーは
  // lastSeenRef で反響を除く。Web版は権限上監視できないので貼り付け追加のみ。
  useEffect(() => {
    if (!isTauri()) return
    const timer = window.setInterval(() => {
      readClipboardText()
        .then((text) => {
          if (shouldRecord(lastSeenRef.current, text)) {
            lastSeenRef.current = text
            setItems((prev) => addToHistory(prev, text))
          }
        })
        .catch(() => {
          // 画像などテキストでない内容は読めないことがある。無視する。
        })
    }, 500)
    return () => window.clearInterval(timer)
  }, [])

  useEffect(() => {
    listRef.current
      ?.querySelector('.history-item.cursor')
      ?.scrollIntoView({ block: 'nearest' })
  }, [cursor])

  const flash = (message: string) => {
    setNotice(message)
    window.setTimeout(() => setNotice(''), 1500)
  }

  const copyText = async (text: string, message: string) => {
    lastSeenRef.current = text
    await writeClipboardText(text)
    flash(message)
  }

  // 選択したらコピーして隠れ、貼り付け先に戻る（Tauri版）。
  const copyAndHide = (item: HistoryItem) => {
    void copyText(item.text, 'コピーしました').then(() => hideWindow())
    setItems((prev) => addToHistory(prev, item.text))
  }

  const handlePaste = (event: React.ClipboardEvent) => {
    const text = event.clipboardData.getData('text')
    if (text) {
      event.preventDefault()
      setItems((prev) => addToHistory(prev, text))
      flash('履歴に追加しました')
    }
  }

  const handleItemClick = (event: React.MouseEvent, item: HistoryItem) => {
    if (event.ctrlKey || event.metaKey) {
      setSelected((prev) => {
        const next = new Set(prev)
        if (next.has(item.id)) next.delete(item.id)
        else next.add(item.id)
        return next
      })
      return
    }
    copyAndHide(item)
  }

  const handleKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      setCursor((prev) =>
        moveSelection(prev, event.key === 'ArrowDown' ? 1 : -1, visible.length),
      )
    } else if (event.key === 'Enter') {
      const item = visible[cursor]
      if (item) {
        event.preventDefault()
        copyAndHide(item)
      }
    } else if (event.key === 'Escape') {
      if (query || selected.size > 0) {
        setQuery('')
        setSelected(new Set())
      } else {
        void hideWindow()
      }
    }
  }

  return (
    <section className="clipboard-history" onPaste={handlePaste} onKeyDown={handleKeyDown}>
      <h2>pita クリップボード履歴</h2>
      <p>
        コピーしたものは自動で履歴に溜まります（Web版はここに貼り付け）。クリックかEnterでコピーして戻り、
        ↑↓で選択、Escで検索クリア、Ctrl+クリックで複数選択してまとめコピーできます。
      </p>
      <input
        className="history-search"
        type="text"
        placeholder="タイプして検索"
        value={query}
        onChange={(e) => { setQuery(e.target.value); setCursor(0) }}
      />
      <div className="history-sort">
        <button
          type="button"
          className={sortMode === 'recent' ? 'history-sort-button active' : 'history-sort-button'}
          onClick={() => { setSortMode('recent'); setCursor(0) }}
        >
          新しい順
        </button>
        <button
          type="button"
          className={sortMode === 'frequent' ? 'history-sort-button active' : 'history-sort-button'}
          onClick={() => { setSortMode('frequent'); setCursor(0) }}
        >
          よく使う順
        </button>
      </div>
      {notice && <p className="history-notice">{notice}</p>}
      {selected.size > 0 && (
        <button
          type="button"
          className="history-join"
          onClick={() => {
            void copyText(joinForPaste(items, selected), `${selected.size}件をまとめてコピーしました`)
            setSelected(new Set())
          }}
        >
          {selected.size}件をまとめてコピー
        </button>
      )}
      <ul className="history-list" ref={listRef}>
        {visible.map((item, index) => (
          <li key={item.id}>
            <button
              type="button"
              className={[
                'history-item',
                selected.has(item.id) ? 'selected' : '',
                index === cursor ? 'cursor' : '',
              ]
                .filter(Boolean)
                .join(' ')}
              onClick={(e) => handleItemClick(e, item)}
              onMouseEnter={() => setCursor(index)}
              title={item.text}
            >
              {item.text.split('\n')[0]}
              {sortMode === 'frequent' && (
                <span className="history-use-count"> ×{item.useCount}</span>
              )}
            </button>
          </li>
        ))}
      </ul>
      {visible.length === 0 && <p>履歴はまだありません。</p>}
    </section>
  )
}
