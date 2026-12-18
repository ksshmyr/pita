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
    await navigator.clipboard.writeText(text)
    flash(message)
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
    void copyText(item.text, 'コピーしました')
    setItems((prev) => addToHistory(prev, item.text))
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
        void copyText(item.text, 'コピーしました')
        setItems((prev) => addToHistory(prev, item.text))
      }
    } else if (event.key === 'Escape') {
      setQuery('')
      setSelected(new Set())
    }
  }

  return (
    <section className="clipboard-history" onPaste={handlePaste} onKeyDown={handleKeyDown}>
      <h2>pita クリップボード履歴</h2>
      <p>
        ここに貼り付け（Ctrl+V）すると履歴に溜まります。クリックかEnterでコピー、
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
