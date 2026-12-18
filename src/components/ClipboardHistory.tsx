import { useEffect, useMemo, useState } from 'react'
import {
  addToHistory,
  joinForPaste,
  searchHistory,
  type HistoryItem,
} from '../lib/history'
import './ClipboardHistory.css'

const STORAGE_KEY = 'pita-history'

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
 */
export default function ClipboardHistory() {
  const [items, setItems] = useState<HistoryItem[]>(loadHistory)
  const [query, setQuery] = useState('')
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [notice, setNotice] = useState('')

  useEffect(() => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(items))
  }, [items])

  const visible = useMemo(() => searchHistory(items, query), [items, query])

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

  return (
    <section className="clipboard-history" onPaste={handlePaste}>
      <h2>pita クリップボード履歴</h2>
      <p>
        ここに貼り付け（Ctrl+V）すると履歴に溜まります。クリックでコピー、
        Ctrl+クリックで複数選択してまとめコピーできます。
      </p>
      <input
        className="history-search"
        type="text"
        placeholder="タイプして検索"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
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
      <ul className="history-list">
        {visible.map((item) => (
          <li key={item.id}>
            <button
              type="button"
              className={selected.has(item.id) ? 'history-item selected' : 'history-item'}
              onClick={(e) => handleItemClick(e, item)}
              title={item.text}
            >
              {item.text.split('\n')[0]}
            </button>
          </li>
        ))}
      </ul>
      {visible.length === 0 && <p>履歴はまだありません。</p>}
    </section>
  )
}
