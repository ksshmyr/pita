import { useEffect, useMemo, useRef, useState } from 'react'
import {
  addImageToHistory,
  addToHistory,
  DISPLAY_LIMIT,
  formatRelativeTime,
  indexForQuickKey,
  moveSelection,
  removeFromHistory,
  restoreToHistory,
  quickKeyForIndex,
  searchHistory,
  SORT_LABELS,
  SORT_MODES,
  sortHistory,
  togglePin,
  type HistoryItem,
  type SortMode,
} from '../lib/history'
import {
  applyDoubleCtrlSettings,
  applySummonHotkey,
  fifoPasteNow,
  hideAndPaste,
  hideWindow,
  isClipboardSecret,
  isTauri,
  setFifoMode,
  readClipboardImage,
  readClipboardText,
  setDisplayPosition,
  setSummonHotkeyCapture,
  shouldRecord,
  shouldRecordImage,
  writeClipboardImage,
  writeClipboardText,
} from '../lib/clipboard'
import { checkExcluded, invalidPatterns, type PatternMode } from '../lib/exclude'
import {
  createAppExcludeRule,
  invalidAppExcludeRules,
  parseAppExcludeRules,
  parseClipboardSource,
  type AppExcludeKind,
  type AppExcludeRule,
  type ClipboardSource,
} from '../lib/app-exclude'
import {
  autostartUiState,
  isAutostartEnabled,
  isPauseChangedPayload,
  PAUSE_CHANGED_EVENT,
  setAutostartEnabled,
  setPausedInTray,
} from '../lib/tray'
import {
  DISPLAY_POSITION_LABELS,
  DISPLAY_POSITION_MODES,
  isDisplayPositionMode,
  type DisplayPositionMode,
} from '../lib/position'
import {
  appendToQueue,
  emptyQueue,
  fifoAdvance,
  fifoCurrent,
  fifoDone,
  fifoPreview,
  fifoRemaining,
  fifoUndo,
  moveQueueItem,
  queueFromLines,
  removeQueueItem,
  splitLines,
  startQueue,
  type FifoQueue,
  type QueueMode,
} from '../lib/fifo'
import {
  createBackup,
  decryptBackup,
  encryptBackup,
  isEncryptedBackupText,
  mergeHistories,
  parseBackup,
} from '../lib/backup'
import { loadStoredHistory, saveStoredHistory } from '../lib/storage'
import {
  clampDoubleCtrlInterval,
  DEFAULT_HOTKEY_SETTINGS,
  DOUBLE_CTRL_INTERVAL_MAX,
  DOUBLE_CTRL_INTERVAL_MIN,
  DOUBLE_CTRL_INTERVAL_STEP,
  HOTKEY_PURPOSE_LABELS,
  HOTKEY_STORAGE_KEY,
  hotkeyFromKeyEvent,
  hotkeyLabel,
  hotkeyMatchesEvent,
  parseHotkeySettings,
  sanitizeHotkeySettings,
  serializeHotkeySettings,
  type HotkeyPurpose,
  type HotkeySettings,
} from '../lib/hotkey'
import {
  createSnippet,
  decodeCsvBytes,
  importTemplates,
  parseTemplatesCsv,
  snippetGroups,
  templatesToCsv,
  updateSnippet,
} from '../lib/templates'
import { expandMacros, inspectMacros, type MacroWarning } from '../lib/macro'
import {
  activeHintContext,
  HINT_TEXTS,
  markHintSeen,
  parseSeenHints,
  serializeSeenHints,
  shouldShowHint,
  type HintContext,
} from '../lib/hint'
import { EditIcon, SearchIcon, StarIcon } from './icons'
import './ClipboardHistory.css'

const SORT_KEY = 'pita-sort-mode'
const PAUSED_KEY = 'pita-paused'
const PATTERNS_KEY = 'pita-exclude-patterns'
const POSITION_KEY = 'pita-display-position'
const AUTO_PASTE_KEY = 'pita-auto-paste'
const PATTERN_MODE_KEY = 'pita-pattern-mode'
const APP_RULES_KEY = 'pita-app-exclude-rules'
const HINT_KEY = 'pita-first-hint'
const SEEN_HINTS_KEY = 'pita-seen-hints'
const USE_COUNT_KEY = 'pita-use-count'

function loadDisplayPosition(): DisplayPositionMode {
  const saved = localStorage.getItem(POSITION_KEY)
  return isDisplayPositionMode(saved) ? saved : 'cursor'
}

function loadSortMode(): SortMode {
  const saved = localStorage.getItem(SORT_KEY)
  return SORT_MODES.includes(saved as SortMode) ? (saved as SortMode) : 'recent'
}

/** 検索キーワードの一致箇所を <mark> で示す。なぜ当たったか一目で分かるように。 */
function Highlighted({ text, query }: { text: string; query: string }) {
  const keywords = query.normalize('NFKC').toLowerCase().split(/\s+/).filter(Boolean)
  if (keywords.length === 0) return <>{text}</>
  const lower = text.normalize('NFKC').toLowerCase()
  const parts: { str: string; hit: boolean }[] = []
  let i = 0
  while (i < text.length) {
    let hitLen = 0
    for (const kw of keywords) {
      if (lower.startsWith(kw, i)) hitLen = Math.max(hitLen, kw.length)
    }
    if (hitLen > 0) {
      parts.push({ str: text.slice(i, i + hitLen), hit: true })
      i += hitLen
    } else {
      const last = parts[parts.length - 1]
      if (last && !last.hit) last.str += text[i]
      else parts.push({ str: text[i], hit: false })
      i += 1
    }
  }
  return (
    <>
      {parts.map((part, idx) =>
        part.hit ? <mark key={idx}>{part.str}</mark> : <span key={idx}>{part.str}</span>,
      )}
    </>
  )
}

/**
 * pita 本体。開いた画面は検索バーとリストだけ（説明文は置かない）。
 * - タイプ即検索、↑↓で選択、Enterでコピーして戻る、Escでクリア/閉じる
 * - Alt+1〜9/a〜z で1キー選択、Ctrl+クリックで複数選択→まとめコピー
 * - Tabで 新しい順/よく使う順/定型文 を切替、Ctrl+Pでピン留め
 * - Ctrl+Shift+Xで監視の一時停止、除外ルールで秘密は記録しない
 */
export default function ClipboardHistory() {
  const [items, setItems] = useState<HistoryItem[]>([])
  const [loaded, setLoaded] = useState(false)
  const [query, setQuery] = useState('')
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [notice, setNotice] = useState('')
  const [undoRemoved, setUndoRemoved] =
    useState<{ item: HistoryItem; index: number } | null>(null)
  const [autoPasteDefault, setAutoPasteDefault] = useState(
    () => localStorage.getItem(AUTO_PASTE_KEY) !== '0',
  )
  const [sortMode, setSortMode] = useState<SortMode>(loadSortMode)
  const [cursor, setCursor] = useState(0)
  const [paused, setPaused] = useState(() => localStorage.getItem(PAUSED_KEY) === '1')
  const [patternsText, setPatternsText] = useState(
    () => localStorage.getItem(PATTERNS_KEY) ?? '',
  )
  const [showSettings, setShowSettings] = useState(false)
  // アプリ / ウィンドウ単位の除外（コピー元指定）。照合形式は patternMode を共有する
  const [appRules, setAppRules] = useState<AppExcludeRule[]>(() =>
    parseAppExcludeRules(localStorage.getItem(APP_RULES_KEY)),
  )
  // 定型文エディタ: 項目id、'new'（新規追加）、null（閉じている）
  const [editingId, setEditingId] = useState<string | 'new' | null>(null)
  const [editGroup, setEditGroup] = useState('')
  const [editNote, setEditNote] = useState('')
  const [editText, setEditText] = useState('')
  const [now, setNow] = useState(() => Date.now())
  const [displayPosition, setDisplayPositionMode] =
    useState<DisplayPositionMode>(loadDisplayPosition)
  // 呼び出しキー設定（代替キー＋Ctrl 2回押し）。保存は登録成功後だけ
  const [hotkeySettings, setHotkeySettings] = useState<HotkeySettings>(() =>
    parseHotkeySettings(localStorage.getItem(HOTKEY_STORAGE_KEY)),
  )
  const [hotkeyError, setHotkeyError] = useState('')
  // キャプチャ中の用途（null はキャプチャしていない）
  const [capturingHotkey, setCapturingHotkey] = useState<HotkeyPurpose | null>(null)
  const [hotkeyBusy, setHotkeyBusy] = useState(false)
  const hotkeySettingsRef = useRef(hotkeySettings)
  const [queue, setQueue] = useState<FifoQueue | null>(null)
  const [backupPassphrase, setBackupPassphrase] = useState('')
  // 除外パターンの解釈。既存パターンがある人は従来どおり正規表現、
  // 新規の人は平文（部分一致）が既定。
  const [patternMode, setPatternMode] = useState<PatternMode>(() => {
    const saved = localStorage.getItem(PATTERN_MODE_KEY)
    if (saved === 'plain' || saved === 'regex') return saved
    return localStorage.getItem(PATTERNS_KEY) ? 'regex' : 'plain'
  })
  // 説明表示: 一度見せたら減らし、文脈が変わった時だけ一度出す（任天堂方式）
  const [seenHints, setSeenHints] = useState<ReadonlySet<HintContext>>(() =>
    parseSeenHints(
      localStorage.getItem(SEEN_HINTS_KEY),
      localStorage.getItem(HINT_KEY) === 'done',
    ),
  )
  const [useCount, setUseCount] = useState(() =>
    Number(localStorage.getItem(USE_COUNT_KEY) ?? 0),
  )
  const closeHint = (context: HintContext) => {
    setSeenHints((prev) => {
      const next = markHintSeen(prev, context)
      localStorage.setItem(SEEN_HINTS_KEY, serializeSeenHints(next))
      if (context === 'first') localStorage.setItem(HINT_KEY, 'done')
      return next
    })
  }
  const [discardArmed, setDiscardArmed] = useState(false)
  // 自動起動（Windows版のみ）。null は未取得で、その間トグルは無効。
  const [autostart, setAutostart] = useState<boolean | null>(null)
  const [autostartBusy, setAutostartBusy] = useState(false)
  const [autostartFailed, setAutostartFailed] = useState(false)
  // 非カーソル行へマウスが入った直後は、出現した行アクションを受け付けない。
  // 「行をクリック＝コピー」のつもりが右端の×削除になる事故を防ぐ。
  const [guardedActionsId, setGuardedActionsId] = useState<string | null>(null)
  const editorSnapshotRef = useRef('')
  const editorRef = useRef<HTMLDivElement>(null)
  const guardTimer = useRef<number | undefined>(undefined)
  const guardRef = useRef<{ id: string; until: number } | null>(null)
  // FIFOを連打されても同じ1件を二度貼らないよう、最新キューをrefでも持つ
  const queueRef = useRef<FifoQueue | null>(null)
  const updateQueue = (next: FifoQueue | null) => {
    queueRef.current = next
    setQueue(next)
  }
  const fileInputRef = useRef<HTMLInputElement>(null)
  const csvInputRef = useRef<HTMLInputElement>(null)
  const editTextRef = useRef<HTMLTextAreaElement>(null)
  const saveErrorShownRef = useRef(false)
  // 容量ガードで保存対象から外れたことの通知（セッションに1回）
  const droppedShownRef = useRef(false)
  // 保存済み履歴を読めなかったか。空のまま保存して読めなかった
  // データを上書きしないための印（コピーすれば復旧として上書きされる）
  const loadFailedRef = useRef(false)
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
  const badPatterns = useMemo(
    () => (patternMode === 'regex' ? invalidPatterns(userPatterns) : []),
    [userPatterns, patternMode],
  )
  const badAppRules = useMemo(
    () => invalidAppExcludeRules(appRules, patternMode),
    [appRules, patternMode],
  )

  // 監視コールバックから最新の設定を読むための参照
  const recordOptionsRef = useRef({ paused, userPatterns, patternMode, appRules })
  useEffect(() => {
    recordOptionsRef.current = { paused, userPatterns, patternMode, appRules }
  }, [paused, userPatterns, patternMode, appRules])

  const flash = (message: string, keepUndo = false) => {
    if (!keepUndo) setUndoRemoved(null)
    setNotice(message)
    window.clearTimeout(noticeTimer.current)
    noticeTimer.current = window.setTimeout(() => {
      setNotice('')
      setUndoRemoved(null)
    }, keepUndo ? 6000 : 1800)
  }

  // 保存済み履歴の読み込み（Windows版はhistory.dpapi、旧形式は移行される）。
  // 読み込み前に監視で拾った分は統合して失わない。
  useEffect(() => {
    let cancelled = false
    loadStoredHistory()
      .then((stored) => {
        if (cancelled) return
        setItems((prev) => mergeHistories(stored, prev))
        setLoaded(true)
      })
      .catch(() => {
        if (cancelled) return
        loadFailedRef.current = true
        setLoaded(true)
        flash('保存済み履歴を読めませんでした')
      })
    return () => {
      cancelled = true
    }
  }, [])

  // 保存（少し待ってまとめる。暗号化に失敗したら平文へ落とさず知らせる）
  useEffect(() => {
    if (!loaded) return
    // 読めなかった保存データを、空の履歴で上書きしない。
    // 何かコピーして履歴ができたら、復旧として保存を再開する。
    if (loadFailedRef.current && items.length === 0) return
    const timer = window.setTimeout(() => {
      saveStoredHistory(items)
        .then((result) => {
          // 容量ガードで外れた分は画面上に残るため、再起動で消える前に知らせる
          if (result.dropped.length > 0 && !droppedShownRef.current) {
            droppedShownRef.current = true
            flash(`容量のため${result.dropped.length}件は保存されません`)
          }
        })
        .catch(() => {
          if (!saveErrorShownRef.current) {
            saveErrorShownRef.current = true
            flash('履歴を暗号化して保存できませんでした')
          }
        })
    }, 250)
    return () => window.clearTimeout(timer)
  }, [items, loaded])

  useEffect(() => {
    localStorage.setItem(POSITION_KEY, displayPosition)
    void setDisplayPosition(displayPosition)
  }, [displayPosition])
  useEffect(() => {
    localStorage.setItem(SORT_KEY, sortMode)
  }, [sortMode])
  useEffect(() => {
    localStorage.setItem(PAUSED_KEY, paused ? '1' : '0')
    // トレイのツールチップとメニュー文言へ同期する。
    // 起動直後にも走るので、保存済みの状態がトレイへ反映される。
    void setPausedInTray(paused).catch(() => {
      // トレイが使えない環境では表示同期だけ諦める（監視自体は効く）
    })
  }, [paused])
  useEffect(() => {
    localStorage.setItem(PATTERNS_KEY, patternsText)
  }, [patternsText])
  useEffect(() => {
    localStorage.setItem(AUTO_PASTE_KEY, autoPasteDefault ? '1' : '0')
  }, [autoPasteDefault])
  useEffect(() => {
    localStorage.setItem(PATTERN_MODE_KEY, patternMode)
  }, [patternMode])
  useEffect(() => {
    localStorage.setItem(APP_RULES_KEY, JSON.stringify(appRules))
  }, [appRules])

  const persistHotkeySettings = (next: HotkeySettings) => {
    hotkeySettingsRef.current = next
    setHotkeySettings(next)
    localStorage.setItem(HOTKEY_STORAGE_KEY, serializeHotkeySettings(next))
  }

  // 起動時に保存済みの呼び出しキー設定をRust側へ適用する。
  // 登録できない（他アプリと競合）場合は既定キーへ戻して知らせる。
  useEffect(() => {
    const initial = hotkeySettingsRef.current
    void applyDoubleCtrlSettings(
      initial.doubleCtrlEnabled,
      initial.doubleCtrlIntervalMs,
    ).catch(() => {})
    void (async () => {
      try {
        await applySummonHotkey(initial.summon, initial.fifo, initial.lifo)
      } catch {
        const fallbackHint = initial.doubleCtrlEnabled
          ? 'Ctrl 2回押しでは呼び出せます。'
          : '設定で別のキーを選び直してください。'
        if (initial.summon === DEFAULT_HOTKEY_SETTINGS.summon) {
          setHotkeyError(
            `呼び出しキー「${hotkeyLabel(initial.summon)}」を登録できませんでした` +
              `（他のアプリと競合している可能性があります）。${fallbackHint}`,
          )
          return
        }
        // 既定の呼び出しキーへ倒す。FIFO/LIFO開始キーが既定と重なっていたら
        // そちらもサニタイズで倒して、3用途の重複を作らない。
        const fallback = sanitizeHotkeySettings({
          summon: DEFAULT_HOTKEY_SETTINGS.summon,
          fifo: initial.fifo,
          lifo: initial.lifo,
        })
        persistHotkeySettings({ ...initial, ...fallback })
        try {
          await applySummonHotkey(fallback.summon, fallback.fifo, fallback.lifo)
          setHotkeyError(
            `保存されていた呼び出しキー「${hotkeyLabel(initial.summon)}」を登録できなかったため、` +
              `既定の「${hotkeyLabel(DEFAULT_HOTKEY_SETTINGS.summon)}」に戻しました。`,
          )
        } catch {
          setHotkeyError(
            `呼び出しキー「${hotkeyLabel(initial.summon)}」も既定の` +
              `「${hotkeyLabel(DEFAULT_HOTKEY_SETTINGS.summon)}」も登録できませんでした` +
              `（他のアプリと競合している可能性があります）。${fallbackHint}`,
          )
        }
      }
    })()
    // 初回だけ適用する（以降の変更は各ハンドラが反映する）
  }, [])

  // キャプチャで一時的に外した呼び出しキーを戻す。戻せなければエラー表示。
  const restoreSummonHotkey = async (): Promise<boolean> => {
    try {
      await setSummonHotkeyCapture(false)
      return true
    } catch {
      setHotkeyError(
        '元の呼び出しキーを登録し直せませんでした。もう一度「変更」を押して設定し直してください。',
      )
      return false
    }
  }

  // 新しいホットキーを確定する。競合・登録失敗時は旧キーのままエラー表示
  // （呼び出しキーはRust側でも旧キーの登録が維持される）。
  // FIFO/LIFO開始はウィンドウ内ショートカットでOS登録しないが、
  // キャプチャ中に外した呼び出しキーを戻してから保存する。
  const commitHotkey = async (purpose: HotkeyPurpose, nextValue: string) => {
    const previous = hotkeySettingsRef.current
    setCapturingHotkey(null)
    if (nextValue === previous[purpose]) {
      // 自分の現在のキーを押した場合は無変更で閉じ、呼び出しキーを戻す
      if (await restoreSummonHotkey()) setHotkeyError('')
      return
    }
    setHotkeyBusy(true)
    try {
      if (purpose === 'summon') {
        await applySummonHotkey(nextValue, previous.fifo, previous.lifo)
      } else if (!(await restoreSummonHotkey())) {
        // 呼び出しキーを戻せなかったら旧キーのままにする
        return
      }
      persistHotkeySettings({ ...previous, [purpose]: nextValue })
      setHotkeyError('')
      flash(
        `${HOTKEY_PURPOSE_LABELS[purpose]}キーを ${hotkeyLabel(nextValue)} にしました`,
      )
    } catch (error) {
      // Rust側で旧キーまで登録し直せなかった場合は、その旨を伝える
      const lostPrevious =
        error instanceof Error && error.message.includes('元のキーも登録し直せませんでした')
      setHotkeyError(
        lostPrevious
          ? `「${hotkeyLabel(nextValue)}」は登録できず、元の` +
              `「${hotkeyLabel(previous.summon)}」も登録し直せませんでした。` +
              '別の組み合わせを試してください。'
          : `「${hotkeyLabel(nextValue)}」は登録できませんでした` +
              `（他のアプリと競合している可能性があります）。` +
              `「${hotkeyLabel(previous[purpose])}」のままです。`,
      )
    } finally {
      setHotkeyBusy(false)
    }
  }

  const startHotkeyCapture = async (purpose: HotkeyPurpose) => {
    setHotkeyError('')
    try {
      // 今の組み合わせを押してもウィンドウが閉じないよう、
      // どの用途のキャプチャでも呼び出しキーを一時的に外す
      await setSummonHotkeyCapture(true)
      setCapturingHotkey(purpose)
    } catch {
      setHotkeyError(
        '現在の呼び出しキーを一時的に外せなかったため、変更を開始できませんでした。',
      )
    }
  }

  const cancelHotkeyCapture = async () => {
    setCapturingHotkey(null)
    await restoreSummonHotkey()
  }

  const updateDoubleCtrl = (patch: Partial<HotkeySettings>) => {
    const next: HotkeySettings = {
      ...hotkeySettingsRef.current,
      ...patch,
    }
    next.doubleCtrlIntervalMs = clampDoubleCtrlInterval(next.doubleCtrlIntervalMs)
    persistHotkeySettings(next)
    void applyDoubleCtrlSettings(
      next.doubleCtrlEnabled,
      next.doubleCtrlIntervalMs,
    ).catch(() => setHotkeyError('Ctrl 2回押しの設定を反映できませんでした。'))
  }

  // 既定に戻す: 呼び出し/FIFO開始/LIFO開始/Ctrl 2回押し全部を既定へ。
  // 呼び出しキーの登録が競合で失敗したら旧summonだけ保持してエラー表示
  // （FIFO/LIFO開始とCtrl 2回押しは既定化する）。
  const resetHotkeySettings = async () => {
    const previous = hotkeySettingsRef.current
    setHotkeyBusy(true)
    try {
      await applySummonHotkey(
        DEFAULT_HOTKEY_SETTINGS.summon,
        DEFAULT_HOTKEY_SETTINGS.fifo,
        DEFAULT_HOTKEY_SETTINGS.lifo,
      )
      persistHotkeySettings({ ...DEFAULT_HOTKEY_SETTINGS })
      setHotkeyError('')
      flash('ホットキーを既定に戻しました')
    } catch {
      // 旧summonがFIFO/LIFOの既定と重なっていたら、そちらを次点へ倒す
      persistHotkeySettings({
        ...DEFAULT_HOTKEY_SETTINGS,
        ...sanitizeHotkeySettings({
          summon: previous.summon,
          fifo: DEFAULT_HOTKEY_SETTINGS.fifo,
          lifo: DEFAULT_HOTKEY_SETTINGS.lifo,
        }),
      })
      setHotkeyError(
        `呼び出しキーを既定の「${hotkeyLabel(DEFAULT_HOTKEY_SETTINGS.summon)}」に` +
          '登録できませんでした（他のアプリと競合している可能性があります）。' +
          `呼び出しキーは「${hotkeyLabel(previous.summon)}」のままです。` +
          'FIFO/LIFO開始キーとCtrl 2回押しは既定に戻しました。',
      )
    } finally {
      setHotkeyBusy(false)
    }
    void applyDoubleCtrlSettings(
      DEFAULT_HOTKEY_SETTINGS.doubleCtrlEnabled,
      DEFAULT_HOTKEY_SETTINGS.doubleCtrlIntervalMs,
    ).catch(() => setHotkeyError('Ctrl 2回押しの設定を反映できませんでした。'))
  }

  // キャプチャ中はキー入力を横取りする（アプリ内のショートカットを発火させない）
  const hotkeyCaptureHandlersRef = useRef({ commitHotkey, cancelHotkeyCapture })
  useEffect(() => {
    hotkeyCaptureHandlersRef.current = { commitHotkey, cancelHotkeyCapture }
  })
  useEffect(() => {
    if (!capturingHotkey) return
    const purpose = capturingHotkey
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault()
      event.stopPropagation()
      if (event.repeat) return
      // 自分の用途は予約から外す（現在の自分のキーで無変更で閉じられる）。
      // 他用途の現在の組み合わせ・内部予約は理由表示してキャプチャ継続。
      const result = hotkeyFromKeyEvent(event, {
        purpose,
        current: hotkeySettingsRef.current,
      })
      if (result.status === 'pending') return
      if (result.status === 'cancel') {
        void hotkeyCaptureHandlersRef.current.cancelHotkeyCapture()
      } else if (result.status === 'invalid') {
        // キャプチャは続けて、別の組み合わせを押せるようにする
        setHotkeyError(result.reason)
      } else {
        void hotkeyCaptureHandlersRef.current.commitHotkey(purpose, result.value)
      }
    }
    // フォーカスを失ったら取消して元のキーを戻す（一時停止状態を残さない）
    const onBlur = () => void hotkeyCaptureHandlersRef.current.cancelHotkeyCapture()
    window.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('blur', onBlur)
    return () => {
      window.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('blur', onBlur)
    }
  }, [capturingHotkey])

  // 設定を閉じたらキャプチャも終わらせ、元のキーを戻す
  useEffect(() => {
    if (!showSettings && capturingHotkey) {
      void hotkeyCaptureHandlersRef.current.cancelHotkeyCapture()
    }
  }, [showSettings, capturingHotkey])

  useEffect(() => {
    if (editingId !== null) editTextRef.current?.focus()
  }, [editingId])

  useEffect(() => {
    searchRef.current?.focus()
    const timer = window.setInterval(() => setNow(Date.now()), 60000)
    return () => window.clearInterval(timer)
  }, [])

  // 呼び出し直し（ウィンドウ再フォーカス）では前回の検索・選択を残さない。
  // 残ると「開いたら絞り込まれたまま」で往復が予測できなくなる。
  // 編集中・設定表示中は作業を壊さないため触らない。
  const busyRef = useRef({ editingId, showSettings })
  useEffect(() => {
    busyRef.current = { editingId, showSettings }
  }, [editingId, showSettings])
  useEffect(() => {
    const onFocus = () => {
      if (busyRef.current.editingId !== null || busyRef.current.showSettings) return
      setQuery('')
      setSelected(new Set())
      setCursor(0)
      anchorRef.current = null
      searchRef.current?.focus()
    }
    window.addEventListener('focus', onFocus)
    return () => window.removeEventListener('focus', onFocus)
  }, [])

  // 並び替えは履歴かモードが変わった時だけ。検索は順序を保つので、
  // キー入力ごとに10,000件を並び替え直さない（docs/performance.md）。
  const sorted = useMemo(() => sortHistory(items, sortMode), [items, sortMode])
  const filtered = useMemo(
    () => searchHistory(sorted, query),
    [sorted, query],
  )
  const visible = useMemo(() => filtered.slice(0, DISPLAY_LIMIT), [filtered])

  // カーソルは表示範囲内に丸めて使う。空リストで↑↓するとmoveSelectionが
  // -1を返し、その後項目が増えてもカーソルが乗らずEnterが効かなくなるため。
  const safeCursor =
    visible.length === 0
      ? 0
      : Math.min(Math.max(cursor, 0), visible.length - 1)
  const pinnedCount = useMemo(() => items.filter((i) => i.pinned).length, [items])
  // まとめ/FIFOの実行順（コピーした順）を番号で見せる
  const selectedOrder = useMemo(() => {
    const ordered = items.filter((i) => selected.has(i.id)).reverse()
    return new Map(ordered.map((item, index) => [item.id, index + 1]))
  }, [items, selected])

  // OSクリップボード自動監視（Tauri版のみ）。Rust側が Windows の
  // WM_CLIPBOARDUPDATE を受けて "clipboard-changed" を送るので、
  // 変化した瞬間だけ読みに行く（旧500msポーリングは廃止）。
  // 重複は addToHistory が吸収し、自分のコピーは lastSeenRef で反響を除く。
  // secret形式はRust側がイベント自体を止め、ここでも内容を読む前に捨てる。
  // 一時停止と除外ルールもここで効く。Web版は権限上監視できないので
  // 貼り付け追加のみ。イベント登録に失敗した場合だけ、監視が止まらない
  // ようポーリングにフォールバックする。
  useEffect(() => {
    if (!isTauri()) return
    let disposed = false
    let unlisten: (() => void) | undefined
    let timer: number | undefined
    let capturing = false
    let pending = false
    let pendingSource: ClipboardSource | null = null

    const captureOnce = async (source: ClipboardSource | null) => {
      // secret形式（パスワードマネージャー等の意思表示）は、内容を
      // 読む前に形式だけで捨てる。履歴にもFIFOキューにも入らない。
      // 起動直後の1回とポーリングフォールバックもここを通る。
      if (await isClipboardSecret()) return
      // コピー直後は所有元がクリップボードを掴んでいて読めないことがある。
      // 短く数回だけ再試行し、それでも駄目なら次の変化を待つ。
      for (let attempt = 0; attempt < 3; attempt++) {
        try {
          const text = await readClipboardText()
          if (text.trim()) {
            lastSeenImageRef.current = null
            if (shouldRecord(lastSeenRef.current, text, { ...recordOptionsRef.current, source })) {
              if (queueRef.current) {
                // FIFO/LIFOモード中のコピーは履歴に残さず、キューだけに集める。
                // 除外ルール・一時停止は shouldRecord で通常どおり効く。
                const collected: HistoryItem = {
                  id: `queue-${Date.now()}-${Math.random().toString(36).slice(2)}`,
                  text,
                  copiedAt: Date.now(),
                  useCount: 1,
                }
                updateQueue(appendToQueue(queueRef.current, collected))
              } else {
                setItems((prev) => addToHistory(prev, text))
              }
            }
            // 除外・一時停止で拾わなかったものも既読にして再判定を避ける
            lastSeenRef.current = text
            return
          }
          break
        } catch {
          if (attempt < 2) {
            await new Promise((resolve) => window.setTimeout(resolve, 50))
          }
        }
      }
      // テキストがなければ画像を試す（一時停止中・除外アプリからは記録しない）
      if (!shouldRecordImage({ ...recordOptionsRef.current, source })) return
      try {
        const image = await readClipboardImage()
        if (image.dataUrl !== lastSeenImageRef.current) {
          lastSeenImageRef.current = image.dataUrl
          if (queueRef.current) {
            // モード中の画像コピーも履歴に残さずキューだけへ
            updateQueue(
              appendToQueue(queueRef.current, {
                id: `queue-${Date.now()}-${Math.random().toString(36).slice(2)}`,
                text: '',
                kind: 'image',
                imageDataUrl: image.dataUrl,
                imageWidth: image.width,
                imageHeight: image.height,
                copiedAt: Date.now(),
                useCount: 1,
              }),
            )
          } else {
            setItems((prev) => addImageToHistory(prev, image))
          }
        }
      } catch {
        // テキストでも画像でもない内容は読めないことがある。無視する。
      }
    }

    // 連続変化で読み取りが重ならないよう、実行中は1回分だけ溜める。
    // 溜める分は最新のコピー元で判定する（古いsourceで誤判定しない）。
    const capture = (source: ClipboardSource | null = null) => {
      if (capturing) {
        pending = true
        pendingSource = source
        return
      }
      capturing = true
      void captureOnce(source).finally(() => {
        capturing = false
        if (pending && !disposed) {
          pending = false
          capture(pendingSource)
        }
      })
    }

    // 起動時点で入っている分も1回拾う（旧ポーリングと同じ挙動）。
    // この時点のコピー元は不明なので source なし＝素通し。
    capture()

    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen<unknown>('clipboard-changed', (event) =>
          capture(parseClipboardSource(event.payload)),
        ),
      )
      .then((fn) => {
        if (disposed) fn()
        else unlisten = fn
      })
      .catch(() => {
        // イベントが使えない環境では監視を止めないためポーリングに戻す
        if (!disposed) timer = window.setInterval(() => capture(), 500)
      })

    return () => {
      disposed = true
      unlisten?.()
      window.clearInterval(timer)
    }
  }, [])

  useEffect(() => {
    listRef.current
      ?.querySelector('.history-item.cursor')
      ?.scrollIntoView({ block: 'nearest' })
  }, [safeCursor, visible])

  // 定型文マクロ展開（{{date}} {{clipboard}} {{fifo}} 等）。
  // 展開は貼り付け/コピー実行時だけ。保存・履歴は記法のまま。
  // fifoItems はキューの残り（貼る順、画像は null）。
  const expandSnippet = async (
    text: string,
    fifoItems: readonly (string | null)[],
  ): Promise<{ text: string; warnings: MacroWarning[]; fifoConsumed: number }> => {
    const info = inspectMacros(text)
    if (!info.hasMacro) return { text, warnings: [], fifoConsumed: 0 }
    let clipboard: string | null = null
    if (info.needsClipboard) {
      // 書き込む前に読む。読めなければ null のまま渡し、記法を残して警告させる
      try {
        clipboard = await readClipboardText()
      } catch {
        clipboard = null
      }
    }
    return expandMacros(text, { now: new Date(), clipboard, fifo: fifoItems })
  }

  const queueFifoTexts = (
    queueSnapshot: FifoQueue | null,
    from: number = queueSnapshot?.index ?? 0,
  ): (string | null)[] =>
    queueSnapshot
      ? queueSnapshot.items
          .slice(from)
          .map((item) => (item.kind === 'image' ? null : item.text))
      : []

  // {{fifo}} で消費した分だけキューを進める。コピー成功後にだけ呼ぶ。
  // 展開中にキューが変わっていたら消費しない（二重消費の防止）。
  const consumeQueue = (queueSnapshot: FifoQueue | null, consumed: number) => {
    if (!queueSnapshot || consumed <= 0) return
    if (queueRef.current !== queueSnapshot) return
    const next = {
      ...queueSnapshot,
      index: Math.min(queueSnapshot.items.length, queueSnapshot.index + consumed),
    }
    if (fifoDone(next)) {
      updateQueue(null)
      if (isTauri()) void setFifoMode(false)
    } else {
      updateQueue(next)
    }
  }

  const macroWarningSuffix = (warnings: MacroWarning[]): string =>
    warnings.length > 0 ? '（マクロの一部を展開できませんでした）' : ''

  const copyText = async (text: string, message: string): Promise<boolean> => {
    try {
      await writeClipboardText(text)
    } catch {
      flash('コピーできませんでした')
      return false
    }
    lastSeenRef.current = text
    flash(message)
    return true
  }

  // 選択したらコピーして隠れる。自動貼り付けは設定の既定に従い、
  // Alt併用で逆転する（クリボー式）。FIFOは明示操作なので常に貼る。
  // コピーに失敗したら順序・カーソル・表示を変えず、通知だけ出す。
  const copyAndHide = async (
    item: HistoryItem,
    mode: 'default' | 'invert' | 'paste' = 'default',
  ): Promise<boolean> => {
    const autoPaste =
      mode === 'paste' ? true : mode === 'invert' ? !autoPasteDefault : autoPasteDefault
    let copied: boolean
    let pendingConsume: { snapshot: FifoQueue | null; consumed: number } | null = null
    if (item.kind === 'image' && item.imageDataUrl) {
      try {
        await writeClipboardImage(item.imageDataUrl)
        lastSeenImageRef.current = item.imageDataUrl
        flash('コピーしました')
        copied = true
      } catch {
        flash('コピーできませんでした')
        copied = false
      }
    } else if (item.pinned) {
      const queueSnapshot = queueRef.current
      const expanded = await expandSnippet(item.text, queueFifoTexts(queueSnapshot))
      copied = await copyText(
        expanded.text,
        'コピーしました' + macroWarningSuffix(expanded.warnings),
      )
      if (copied) pendingConsume = { snapshot: queueSnapshot, consumed: expanded.fifoConsumed }
    } else {
      copied = await copyText(item.text, 'コピーしました')
    }
    if (!copied) return false
    // 使った項目は先頭へ移るので、カーソルも先頭へ追従させる。
    // 残すと次にEnterしたとき別の項目をコピーしてしまう（E2Eで発見）。
    setCursor(0)
    const uses = Number(localStorage.getItem(USE_COUNT_KEY) ?? 0) + 1
    localStorage.setItem(USE_COUNT_KEY, String(uses))
    setUseCount(uses)
    setItems((prev) =>
      item.kind === 'image' && item.imageDataUrl
        ? addImageToHistory(prev, {
            dataUrl: item.imageDataUrl,
            width: item.imageWidth ?? 0,
            height: item.imageHeight ?? 0,
          })
        : addToHistory(prev, item.text),
    )
    if (autoPaste) await hideAndPaste()
    else await hideWindow()
    if (pendingConsume) consumeQueue(pendingConsume.snapshot, pendingConsume.consumed)
    return true
  }

  const handlePaste = async (event: React.ClipboardEvent) => {
    // エディタや設定の入力欄への貼り付けは通常の編集として通す
    if ((event.target as HTMLElement).closest('.snippet-editor, .settings-panel')) return
    const text = event.clipboardData.getData('text')
    if (!text) return
    event.preventDefault()
    if (!text.trim()) {
      flash('空白だけなので記録しませんでした')
      return
    }
    if (paused) {
      flash('監視は一時停止中です')
      return
    }
    if (isTauri() && (event.target as HTMLElement) === searchRef.current) {
      // デスクトップ版は監視で履歴に入る。検索欄への貼り付けは検索として通す
      return
    }
    if (await isClipboardSecret()) {
      flash('secret形式のため記録しませんでした')
      return
    }
    if (checkExcluded(text, userPatterns, patternMode).excluded) {
      flash('除外ルールに当たるため記録しませんでした')
      return
    }
    if (queueRef.current) {
      // モード中のコピーは履歴に残さずキューだけへ（除外は上で判定済み）
      updateQueue(
        appendToQueue(queueRef.current, {
          id: `queue-${Date.now()}-${Math.random().toString(36).slice(2)}`,
          text,
          copiedAt: Date.now(),
          useCount: 1,
        }),
      )
      flash('キューに追加しました（履歴には残しません）')
    } else {
      setItems((prev) => addToHistory(prev, text))
      flash('履歴に追加しました')
    }
  }

  const toggleSelected = (item: HistoryItem) => {
    setSelected((prev) => {
      const next = new Set(prev)
      if (next.has(item.id)) next.delete(item.id)
      else next.add(item.id)
      return next
    })
  }

  const deleteItem = (item: HistoryItem) => {
    const { items: next, removed } = removeFromHistory(items, item.id)
    if (!removed) return
    setItems(next)
    setSelected((prev) => {
      const copy = new Set(prev)
      copy.delete(item.id)
      return copy
    })
    setCursor((prev) => Math.max(0, Math.min(prev, visible.length - 2)))
    anchorRef.current = null // 行がずれるので範囲選択のアンカーは捨てる
    setUndoRemoved(removed)
    flash('1件削除しました（Ctrl+Zで元に戻す）', true)
    searchRef.current?.focus()
  }

  const undoDelete = () => {
    if (!undoRemoved) return
    setItems((prev) => restoreToHistory(prev, undoRemoved))
    setUndoRemoved(null)
    flash('元に戻しました')
    searchRef.current?.focus()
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
    if (event.ctrlKey || event.metaKey || event.shiftKey) {
      // アンカーがないShift+クリックも通常クリック（コピー）にせず選択にする
      anchorRef.current = index
      toggleSelected(item)
      return
    }
    void copyAndHide(item, event.altKey ? 'invert' : 'default')
  }

  const startEditing = (item: HistoryItem) => {
    setEditingId(item.id)
    setEditGroup(item.group ?? '')
    setEditNote(item.note ?? '')
    setEditText(item.text)
    editorSnapshotRef.current = JSON.stringify([item.group ?? '', item.note ?? '', item.text])
    setDiscardArmed(false)
  }

  const startNewSnippet = () => {
    setEditingId('new')
    setEditGroup('')
    setEditNote('')
    setEditText('')
    editorSnapshotRef.current = JSON.stringify(['', '', ''])
    setDiscardArmed(false)
  }

  /** 未保存の変更があるときは、Esc/やめる の1回目では破棄しない */
  const closeEditor = () => {
    const dirty =
      JSON.stringify([editGroup, editNote, editText]) !== editorSnapshotRef.current
    if (dirty && !discardArmed) {
      setDiscardArmed(true)
      flash('変更があります。もう一度Escで破棄します')
      return
    }
    setDiscardArmed(false)
    setEditingId(null)
    searchRef.current?.focus()
  }

  const saveEditing = () => {
    if (!editingId) return
    if (!editText.trim()) {
      flash('本文を入力してください')
      editTextRef.current?.focus()
      return
    }
    const draft = { group: editGroup, note: editNote, text: editText }
    setItems((prev) =>
      editingId === 'new' ? createSnippet(prev, draft) : updateSnippet(prev, editingId, draft),
    )
    setEditingId(null)
    flash('定型文に保存しました')
    searchRef.current?.focus()
  }

  const deleteEditing = () => {
    if (!editingId || editingId === 'new') return
    const item = items.find((i) => i.id === editingId)
    setEditingId(null)
    if (item) deleteItem(item)
  }

  // 定型文CSV: 取り込みはUTF-8/Shift_JIS両対応、書き出しはExcel向けにBOM付きUTF-8
  const importCsv = async (file: File) => {
    try {
      const text = decodeCsvBytes(new Uint8Array(await file.arrayBuffer()))
      const { rows, skipped } = parseTemplatesCsv(text)
      if (rows.length === 0) {
        flash('取り込める定型文がありませんでした（グループ,メモ,本文 のCSV）')
        return
      }
      const result = importTemplates(items, rows)
      setItems(result.items)
      setSortMode('snippets')
      setCursor(0)
      flash(
        `CSV取り込み: 追加${result.added}件・更新${result.updated}件` +
          (skipped > 0 ? `・本文なし${skipped}件を飛ばしました` : ''),
      )
    } catch {
      flash('CSVを読み込めませんでした')
    }
  }

  const exportCsv = () => {
    if (pinnedCount === 0) {
      flash('書き出す定型文がまだありません')
      return
    }
    const blob = new Blob(['\uFEFF' + templatesToCsv(items)], {
      type: 'text/csv;charset=utf-8',
    })
    const url = URL.createObjectURL(blob)
    const anchor = document.createElement('a')
    anchor.href = url
    anchor.download = `pita-templates-${new Date().toISOString().slice(0, 10)}.csv`
    anchor.click()
    URL.revokeObjectURL(url)
    flash(`定型文${pinnedCount}件をCSVに書き出しました`)
  }

  // FIFO/LIFO連続貼り付け（クリボー式）:
  // モード開始→コピーで集める→Ctrl+Vを押すたびに1件ずつ貼る（Windows版）。
  // Web版は横取りできないため、Enter（または「貼る」）で1件ずつ進める。
  const beginQueue = (next: FifoQueue, message: string) => {
    updateQueue(next)
    setSelected(new Set())
    anchorRef.current = null
    flash(message)
    if (isTauri()) void setFifoMode(true)
    searchRef.current?.focus()
  }

  const endQueue = (message?: string) => {
    updateQueue(null)
    if (isTauri()) void setFifoMode(false)
    if (message) flash(message)
  }

  const startSelectedQueue = (mode: QueueMode) => {
    const next = startQueue(items, selected, mode)
    if (next.items.length === 0) return
    beginQueue(
      next,
      `${mode.toUpperCase()}開始: ${next.items.length}件を順に貼ります` +
        (isTauri() ? '（Ctrl+Vで1件ずつ、Escで終了）' : '（Enterで1件ずつ）'),
    )
  }

  // 改行区切りテキストを1行ずつ貼る（クリボー式）
  const startLinesQueue = () => {
    const source = items.find((i) => selected.has(i.id) && i.kind !== 'image')
    if (!source) return
    const next = queueFromLines(source)
    if (next.items.length === 0) return
    beginQueue(next, `1行ずつ貼ります: ${next.items.length}行`)
  }

  // 空キューで開始し、以降のコピーを集める
  const startCollectQueue = (mode: QueueMode) => {
    beginQueue(
      emptyQueue(mode),
      `${mode.toUpperCase()}開始: コピーするとキューに集まります`,
    )
  }

  /** 次の1件をクリップボードへ入れる。反響で二重に集めないよう先に既読化する。 */
  const writeQueueItem = async (
    item: HistoryItem,
    expandedText?: string,
  ): Promise<boolean> => {
    try {
      if (item.kind === 'image' && item.imageDataUrl) {
        lastSeenImageRef.current = item.imageDataUrl
        await writeClipboardImage(item.imageDataUrl)
      } else {
        const text = expandedText ?? item.text
        lastSeenRef.current = text
        await writeClipboardText(text)
      }
      return true
    } catch {
      flash('コピーできませんでした')
      return false
    }
  }

  const pasteNextInQueue = async (fromHook = false) => {
    const active = queueRef.current ?? queue
    if (!active) return
    const current = fifoCurrent(active)
    if (!current) {
      if (!fromHook) flash('キューは空です。コピーすると集まります')
      return
    }
    // 連打でも同じ1件を二度貼らないよう先に進め、コピー失敗時だけ戻す
    const advanced = fifoAdvance(active)
    const done = fifoDone(advanced)
    updateQueue(done ? null : advanced)
    // 定型文の行はマクロ展開する。{{fifo}} は自分より後ろの残りから引き、
    // 消費した分は成功後に追加で進める（先に進めた分と二重に数えない）。
    const expanded =
      current.pinned && current.kind !== 'image'
        ? await expandSnippet(current.text, queueFifoTexts(active, active.index + 1))
        : null
    const consumeExpanded = () => {
      if (expanded && !done) consumeQueue(advanced, expanded.fifoConsumed)
    }
    if (fromHook) {
      // 横取りしたCtrl+Vの代わりに、入れた1件を合成入力で貼る
      if (await writeQueueItem(current, expanded?.text)) {
        await fifoPasteNow()
        consumeExpanded()
        if (expanded && expanded.warnings.length > 0) {
          flash('マクロの一部を展開できませんでした')
        }
        if (done || !queueRef.current) endQueue()
      } else if (queueRef.current === (done ? null : advanced)) {
        updateQueue(active)
      }
      return
    }
    // Enter方式（Web版フォールバック／編集中）も同じ書き込み経路。
    // 履歴への再追加はしない（1行ずつの行が履歴を汚さないため）。
    if (await writeQueueItem(current, expanded?.text)) {
      flash('コピーしました' + macroWarningSuffix(expanded?.warnings ?? []))
      await hideAndPaste()
      consumeExpanded()
      if (done || !queueRef.current) endQueue()
      else if (isTauri()) void setFifoMode(true)
    } else if (queueRef.current === (done ? null : advanced)) {
      updateQueue(active)
    }
  }

  const undoQueue = () => {
    const active = queueRef.current ?? queue
    if (!active || active.index === 0) return
    updateQueue(fifoUndo(active))
    flash('1件戻しました')
  }

  // 残りを連結して一度に貼る（クリボーの連結）。
  // 定型文の行は日時・クリップボードのマクロだけ展開する。
  // キュー自体を連結しているので {{fifo}} は引かず、記法を残して警告する。
  const joinQueue = async () => {
    const active = queueRef.current ?? queue
    if (!active) return
    const rest = active.items.slice(active.index)
    const textItems = rest.filter((item) => item.kind !== 'image')
    const skipped = rest.length - textItems.length
    if (textItems.length === 0) {
      flash('連結できるテキストが残っていません')
      return
    }
    const warnings: MacroWarning[] = []
    const parts: string[] = []
    for (const item of textItems) {
      if (item.pinned) {
        const expanded = await expandSnippet(item.text, [])
        parts.push(expanded.text)
        warnings.push(...expanded.warnings)
      } else {
        parts.push(item.text)
      }
    }
    const text = parts.join('\n')
    lastSeenRef.current = text
    if (
      !(await copyText(
        text,
        `${textItems.length}件を連結しました` +
          (skipped > 0 ? `（画像${skipped}件は除く）` : '') +
          macroWarningSuffix(warnings),
      ))
    )
      return
    endQueue()
    await hideAndPaste()
  }

  // まとめ貼り: 選択した項目をコピーした順（古い順）で連結する。
  // 定型文はマクロ展開し、{{fifo}} の消費は項目をまたいで続く。
  const joinSelected = async (autoPaste: boolean) => {
    const ordered = items
      .filter((item) => selected.has(item.id) && item.kind !== 'image')
      .reverse()
    const hiddenCount = [...selected].filter(
      (id) => !visible.some((item) => item.id === id),
    ).length
    const queueSnapshot = queueRef.current
    let fifoItems = queueFifoTexts(queueSnapshot)
    let fifoConsumed = 0
    const warnings: MacroWarning[] = []
    const parts: string[] = []
    for (const item of ordered) {
      if (item.pinned) {
        const expanded = await expandSnippet(item.text, fifoItems)
        parts.push(expanded.text)
        warnings.push(...expanded.warnings)
        fifoItems = fifoItems.slice(expanded.fifoConsumed)
        fifoConsumed += expanded.fifoConsumed
      } else {
        parts.push(item.text)
      }
    }
    const copied = await copyText(
      parts.join('\n'),
      (ordered.length < selected.size
        ? `テキスト${ordered.length}件をまとめました（画像は除く）`
        : `${selected.size}件をまとめました`) +
        (hiddenCount > 0 ? `（検索で非表示の${hiddenCount}件を含む）` : '') +
        macroWarningSuffix(warnings),
    )
    if (!copied) return // 失敗時は選択を残して再試行できるようにする
    setSelected(new Set())
    anchorRef.current = null
    searchRef.current?.focus()
    if (autoPaste) await hideAndPaste()
    else await hideWindow()
    consumeQueue(queueSnapshot, fifoConsumed)
  }

  // Rustフックからのイベント（Ctrl+V横取り・Ctrl+Shift+Z・Esc）。
  // 最新のハンドラをref経由で呼ぶ。
  const fifoHandlersRef = useRef({ pasteNextInQueue, undoQueue, endQueue })
  useEffect(() => {
    fifoHandlersRef.current = { pasteNextInQueue, undoQueue, endQueue }
  })
  useEffect(() => {
    if (!isTauri()) return
    let disposed = false
    const unlisteners: (() => void)[] = []
    void import('@tauri-apps/api/event')
      .then(async ({ listen }) => {
        const pairs: [string, () => void][] = [
          ['fifo-paste-request', () => void fifoHandlersRef.current.pasteNextInQueue(true)],
          ['fifo-undo-request', () => fifoHandlersRef.current.undoQueue()],
          ['fifo-stop-request', () => fifoHandlersRef.current.endQueue('FIFO/LIFOを終了しました')],
        ]
        for (const [event, handler] of pairs) {
          const fn = await listen(event, handler)
          if (disposed) fn()
          else unlisteners.push(fn)
        }
      })
      .catch(() => {
        // イベントが使えない環境ではEnter方式に留まる
      })
    return () => {
      disposed = true
      unlisteners.forEach((fn) => fn())
    }
  }, [])

  // トレイメニューからの一時停止・再開をフロントの paused 状態へ反映する。
  // 反映後は上の effect が set_paused で Rust へ戻すが、set_paused は
  // イベントを出さないので往復ループにはならない。
  useEffect(() => {
    if (!isTauri()) return
    let disposed = false
    let unlisten: (() => void) | undefined
    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen(PAUSE_CHANGED_EVENT, (event) => {
          if (!isPauseChangedPayload(event.payload)) return
          if (event.payload !== recordOptionsRef.current.paused) {
            flash(event.payload ? '監視を一時停止しました' : '監視を再開しました')
          }
          setPaused(event.payload)
        }),
      )
      .then((fn) => {
        if (disposed) fn()
        else unlisten = fn
      })
      .catch(() => {
        // イベントが使えない環境では画面内の切り替えに留まる
      })
    return () => {
      disposed = true
      unlisten?.()
    }
    // flash は毎レンダー作り直されるが、購読は一度だけでよい
  }, [])

  // 自動起動の現在状態を設定トグルへ反映する（Windows版のみ）。
  useEffect(() => {
    if (!isTauri()) return
    let cancelled = false
    isAutostartEnabled()
      .then((enabled) => {
        if (!cancelled) setAutostart(enabled)
      })
      .catch(() => {
        if (!cancelled) setAutostartFailed(true)
      })
    return () => {
      cancelled = true
    }
  }, [])

  const toggleAutostart = async (enabled: boolean) => {
    setAutostartBusy(true)
    try {
      await setAutostartEnabled(enabled)
      setAutostart(enabled)
      setAutostartFailed(false)
      flash(enabled ? '自動起動をオンにしました' : '自動起動をオフにしました')
    } catch {
      flash('自動起動の設定を変更できませんでした')
      // 実状態と表示が食い違わないよう読み直す
      try {
        setAutostart(await isAutostartEnabled())
      } catch {
        setAutostart(null)
        setAutostartFailed(true)
      }
    } finally {
      setAutostartBusy(false)
    }
  }

  // バックアップ: パスフレーズがあれば暗号化、なければ平文JSONで書き出す
  const exportBackup = async () => {
    const text = backupPassphrase
      ? await encryptBackup(items, backupPassphrase)
      : JSON.stringify(createBackup(items), null, 2)
    const blob = new Blob([text], { type: 'application/json' })
    const url = URL.createObjectURL(blob)
    const anchor = document.createElement('a')
    anchor.href = url
    anchor.download = `pita-backup-${new Date().toISOString().slice(0, 10)}.json`
    anchor.click()
    URL.revokeObjectURL(url)
    flash(backupPassphrase ? '暗号化バックアップを書き出しました' : 'バックアップを書き出しました')
  }

  const importBackup = async (file: File) => {
    try {
      const text = await file.text()
      const backup = isEncryptedBackupText(text)
        ? await decryptBackup(text, backupPassphrase)
        : parseBackup(text)
      setItems((prev) => mergeHistories(prev, backup.items))
      flash(`バックアップを読み込みました（${backup.items.length}件）`)
    } catch (error) {
      flash(error instanceof Error ? error.message : '読み込めませんでした')
    }
  }

  const cycleSortMode = (dir: 1 | -1 = 1) => {
    const next =
      SORT_MODES[(SORT_MODES.indexOf(sortMode) + dir + SORT_MODES.length) % SORT_MODES.length]
    setSortMode(next)
    setCursor(0)
    anchorRef.current = null // 並びが変わるので範囲選択のアンカーは捨てる
    flash(`並び替え: ${SORT_LABELS[next]}`)
  }

  const handleKeyDown = (event: React.KeyboardEvent) => {
    // IME変換中は確定Enter・候補矢印・取消Escを横取りしない（日本語入力が主用途）
    if (event.nativeEvent.isComposing || event.keyCode === 229) return
    const inEditor = editingId !== null
    const target = event.target as HTMLElement
    const inSearch = target === searchRef.current
    const inTextField =
      target.closest('textarea, select') !== null ||
      (target instanceof HTMLInputElement &&
        !inSearch &&
        ['text', 'password', 'search', ''].includes(target.type))
    // FIFO/LIFO開始は検索欄フォーカス時（エディタ中除く）に、設定した
    // 組み合わせ（修飾キーの完全一致＋物理キーcode）で開始する。
    // F2編集・Altクイックキー等より先に判定し、設定したキーが
    // それらと重なってもFIFO/LIFO開始が勝つ。
    if (inSearch && !inEditor) {
      if (hotkeyMatchesEvent(hotkeySettings.fifo, event.nativeEvent)) {
        event.preventDefault()
        startCollectQueue('fifo')
        return
      }
      if (hotkeyMatchesEvent(hotkeySettings.lifo, event.nativeEvent)) {
        event.preventDefault()
        startCollectQueue('lifo')
        return
      }
    }
    const pauseToggle =
      event.key.toLowerCase() === 'x' && event.ctrlKey && event.shiftKey
    const settingsToggle = event.key === ',' && (event.ctrlKey || event.metaKey)
    if (settingsToggle && !inEditor) {
      event.preventDefault()
      setShowSettings((prev) => {
        if (prev) searchRef.current?.focus()
        return !prev
      })
      return
    }
    if (inEditor && event.key === 'Tab') {
      // エディタ表示中はTabをエディタ内で循環させ、背後へ漏らさない
      const focusables = editorRef.current?.querySelectorAll<HTMLElement>(
        'input:not([type="hidden"]), textarea, button:not(:disabled)',
      )
      if (focusables && focusables.length > 0) {
        event.preventDefault()
        const list = [...focusables]
        const current = list.indexOf(document.activeElement as HTMLElement)
        const next = event.shiftKey
          ? list[(current - 1 + list.length) % list.length]
          : list[(current + 1) % list.length]
        next.focus()
      }
      return
    }
    if (inTextField && !pauseToggle) {
      if (event.key === 'Escape') {
        if (inEditor) closeEditor()
        else if (showSettings) {
          setShowSettings(false)
          searchRef.current?.focus()
        }
      }
      return
    }
    if (pauseToggle) {
      event.preventDefault()
      setPaused((prev) => {
        flash(prev ? '監視を再開しました' : '監視を一時停止しました')
        return !prev
      })
      return
    }
    // ここから先の履歴操作は検索欄フォーカス時だけ。
    // ボタン上のEnter/Delete/矢印を横取りすると誤貼り付けになる。
    if (!inSearch) {
      if (event.key === 'Escape' && showSettings) {
        setShowSettings(false)
        searchRef.current?.focus()
      } else if (event.key === 'Escape' && inEditor) {
        closeEditor()
      }
      return
    }
    if (event.key === 'Tab' && !inEditor && !showSettings) {
      // Tabは検索欄からだけ並び替えに使う。設定表示中は通常の移動に戻す
      event.preventDefault()
      cycleSortMode(event.shiftKey ? -1 : 1)
    } else if (event.key === 'F2' && !inEditor) {
      const item = visible[safeCursor]
      if (item) {
        event.preventDefault()
        startEditing(item)
      }
    } else if (event.key === ' ' && (event.ctrlKey || event.metaKey) && !inEditor) {
      const item = visible[safeCursor]
      if (item) {
        event.preventDefault()
        anchorRef.current = safeCursor
        toggleSelected(item)
      }
    } else if (event.key.toLowerCase() === 'p' && (event.ctrlKey || event.metaKey) && !inEditor) {
      const item = visible[safeCursor]
      if (item) {
        event.preventDefault()
        setItems((prev) => togglePin(prev, item.id))
        flash(item.pinned ? 'ピン留めを外しました' : '定型文にピン留めしました')
      }
    } else if (
      event.key.toLowerCase() === 'z' &&
      event.ctrlKey &&
      event.shiftKey &&
      queue &&
      !inEditor
    ) {
      // クリボー式の1件戻す（モード中はフック側でも効く）
      event.preventDefault()
      undoQueue()
    } else if (event.key === 'Enter' && queue && !inEditor) {
      // FIFO中は検索文字があってもEnterはFIFOを進める（キューバー表示と一致させる）
      event.preventDefault()
      void pasteNextInQueue()
    } else if (event.altKey && event.key === 'Enter' && !inEditor) {
      const item = visible[safeCursor]
      if (item) {
        event.preventDefault()
        void copyAndHide(item, 'invert')
      }
    } else if (event.altKey && !inEditor) {
      const index = indexForQuickKey(event.key)
      const item = index >= 0 ? visible[index] : undefined
      if (item) {
        event.preventDefault()
        void copyAndHide(item)
      }
    } else if (event.key === 'Delete' && !inEditor && !query) {
      // 検索文字の削除と衝突しないよう、クエリが空のときだけ行を消す
      const item = visible[safeCursor]
      if (item) {
        event.preventDefault()
        deleteItem(item)
      }
    } else if (
      event.key.toLowerCase() === 'z' &&
      (event.ctrlKey || event.metaKey) &&
      undoRemoved &&
      !query &&
      !inEditor
    ) {
      // 検索中は文字のundoを優先する
      event.preventDefault()
      undoDelete()
    } else if (
      (event.key === 'ArrowDown' || event.key === 'ArrowUp' ||
        event.key === 'PageDown' || event.key === 'PageUp') &&
      !inEditor
    ) {
      event.preventDefault()
      const delta =
        event.key === 'ArrowDown' ? 1
        : event.key === 'ArrowUp' ? -1
        : event.key === 'PageDown' ? 10
        : -10
      setCursor(moveSelection(safeCursor, delta, visible.length))
    } else if ((event.key === 'Home' || event.key === 'End') && !query && !inEditor) {
      event.preventDefault()
      setCursor(event.key === 'Home' ? 0 : Math.max(0, visible.length - 1))
    } else if (
      event.key.toLowerCase() === 'z' &&
      (event.ctrlKey || event.metaKey) &&
      queue &&
      !query &&
      !inEditor
    ) {
      event.preventDefault()
      undoQueue()
    } else if (event.key === 'Enter' && !inEditor) {
      const item = visible[safeCursor]
      if (item) {
        event.preventDefault()
        void copyAndHide(item)
      }
    } else if (event.key === 'Escape') {
      if (inEditor) {
        closeEditor()
      } else if (showSettings) {
        setShowSettings(false)
        searchRef.current?.focus()
      } else if (query) {
        setQuery('')
        setCursor(0)
      } else if (selected.size > 0) {
        setSelected(new Set())
        anchorRef.current = null
      } else if (queue) {
        endQueue('FIFO/LIFOを終了しました')
      } else {
        void hideWindow()
      }
    }
  }

  const emptyMessage =
    sortMode === 'snippets' && pinnedCount === 0
      ? '定型文はまだありません。「＋ 定型文を追加」かCSV取り込み、履歴の行で Ctrl+P かピン留めボタンを押すと作れます。'
      : items.length === 0
        ? 'コピーすると、ここに溜まります。'
        : null

  const hintContext = activeHintContext({
    queueActive: queue !== null,
    snippetsView: sortMode === 'snippets',
    seen: seenHints,
    useCount,
  })
  // フッタのキー説明も学習期間だけ。覚えたら常時表示しない
  const showFooterHints = shouldShowHint('first', seenHints, useCount)

  return (
    <main
      className={`clipboard-history${showSettings ? ' settings-open' : ''}`}
      aria-label="クリップボード履歴"
      aria-busy={!loaded}
      onPaste={handlePaste}
      onKeyDown={handleKeyDown}
    >
      <h1 className="visually-hidden">pita クリップボード履歴</h1>
      <header className="search-bar">
        <span className="search-icon" aria-hidden="true"><SearchIcon /></span>
        <input
          ref={searchRef}
          className="history-search"
          type="text"
          name="history-search"
          autoComplete="off"
          spellCheck={false}
          enterKeyHint="search"
          placeholder="検索（タイプで絞り込み）"
          value={query}
          onChange={(e) => { setQuery(e.target.value); setCursor(0); anchorRef.current = null }}
          role="combobox"
          aria-expanded={visible.length > 0}
          aria-controls="history-listbox"
          aria-activedescendant={
            visible[safeCursor] ? `history-option-${visible[safeCursor].id}` : undefined
          }
          aria-label="履歴を検索"
        />
        {query ? (
          <button
            type="button"
            className="search-clear"
            onClick={() => { setQuery(''); setCursor(0); searchRef.current?.focus() }}
            aria-label="検索をクリア"
          >
            ×
          </button>
        ) : (
          // クリアボタンの場所を予約し、出入りで隣を動かさない
          <span className="search-clear-slot" aria-hidden="true" />
        )}
        <span className="search-count">
          {filtered.length > visible.length
            ? `${visible.length}/${filtered.length}件`
            : `${filtered.length}件`}
        </span>
      </header>

      {hintContext && (
        <div className="first-hint">
          <span>{HINT_TEXTS[hintContext]}</span>
          <button
            type="button"
            className="first-hint-close"
            aria-label="ヒントを閉じる"
            onClick={() => {
              closeHint(hintContext)
              searchRef.current?.focus()
            }}
          >
            ×
          </button>
        </div>
      )}

      {paused && (
        <div className="paused-bar" role="status">
          <span>監視を一時停止中です（コピーは記録されません）</span>
          <button
            type="button"
            className="paused-resume"
            onClick={() => {
              setPaused(false)
              flash('監視を再開しました')
              searchRef.current?.focus()
            }}
          >
            再開する
          </button>
        </div>
      )}

      {queue && (
        <div className="queue-bar" role="status" aria-label={`${queue.mode.toUpperCase()}モード`}>
          <div className="queue-head">
            <span className="queue-label">
              {queue.mode.toUpperCase()} 残り{fifoRemaining(queue)}件 · 次 
              {fifoCurrent(queue)
                ? fifoPreview(fifoCurrent(queue)!)
                : 'コピーすると集まります'}
            </span>
            <button
              type="button"
              className="queue-paste"
              onClick={() => void pasteNextInQueue()}
              disabled={!fifoCurrent(queue)}
              title={isTauri() ? '貼り付け先ではCtrl+Vで1件ずつ貼れます' : 'Enterでも貼れます'}
            >
              貼る ({isTauri() ? 'Ctrl+V' : 'Enter'})
            </button>
            {queue.index > 0 && (
              <button
                type="button"
                className="queue-button"
                onClick={undoQueue}
                title="キューの位置を1件戻す（Ctrl+Shift+Z。貼り付け先の文字は消えません）"
              >
                1件戻す
              </button>
            )}
            {fifoRemaining(queue) >= 2 && (
              <button
                type="button"
                className="queue-button"
                onClick={() => void joinQueue()}
                title="残りを改行連結して一度に貼ります"
              >
                残りを連結
              </button>
            )}
            <button
              type="button"
              className="queue-button"
              onClick={() => endQueue('FIFO/LIFOを終了しました')}
              title="モードを終了します（Esc）"
            >
              {queue.mode.toUpperCase()}を終了
            </button>
          </div>
          {queue.items.length > 0 && (
            <ol className="queue-list" aria-label="キューの中身">
              {queue.items.map((item, position) => (
                <li
                  key={`${item.id}-${position}`}
                  className={
                    position < queue.index
                      ? 'queue-item done'
                      : position === queue.index
                        ? 'queue-item next'
                        : 'queue-item'
                  }
                >
                  <span className="queue-pos">
                    {position < queue.index ? '済' : position - queue.index + 1}
                  </span>
                  <span className="queue-text">{fifoPreview(item)}</span>
                  {position >= queue.index && (
                    <span className="queue-item-actions">
                      <button
                        type="button"
                        className="queue-mini"
                        disabled={position === queue.index}
                        aria-label={`「${fifoPreview(item)}」を1つ前へ`}
                        onClick={() => updateQueue(moveQueueItem(queue, position, position - 1))}
                      >
                        ↑
                      </button>
                      <button
                        type="button"
                        className="queue-mini"
                        disabled={position === queue.items.length - 1}
                        aria-label={`「${fifoPreview(item)}」を1つ後ろへ`}
                        onClick={() => updateQueue(moveQueueItem(queue, position, position + 1))}
                      >
                        ↓
                      </button>
                      <button
                        type="button"
                        className="queue-mini"
                        aria-label={`「${fifoPreview(item)}」をキューから外す`}
                        onClick={() => {
                          const next = removeQueueItem(queue, position)
                          if (fifoDone(next) && next.items.length > 0) endQueue()
                          else updateQueue(next)
                        }}
                      >
                        ×
                      </button>
                    </span>
                  )}
                </li>
              ))}
            </ol>
          )}
        </div>
      )}

      {showSettings && (
        <div className="settings-panel" id="settings-panel" aria-label="除外と監視の設定">
          <label className="settings-row">
            <input
              type="checkbox"
              checked={paused}
              onChange={(e) => setPaused(e.target.checked)}
            />
            監視を一時停止する（Ctrl+Shift+X）
          </label>
          <label className="settings-row">
            <input
              type="checkbox"
              checked={autoPasteDefault}
              onChange={(e) => setAutoPasteDefault(e.target.checked)}
            />
            選んだら自動で貼り付ける（Alt併用で逆転）
          </label>
          <label className="settings-row">
            <input
              type="checkbox"
              checked={autostartUiState(isTauri(), autostart, autostartBusy).checked}
              disabled={autostartUiState(isTauri(), autostart, autostartBusy).disabled}
              onChange={(e) => void toggleAutostart(e.target.checked)}
            />
            Windows起動時に自動で起動する
            {!isTauri() && '（Windows版で有効）'}
            {isTauri() && autostartFailed && '（状態を取得できませんでした）'}
          </label>
          <p className="settings-note">
            ウィンドウを閉じてもトレイに常駐します。終了はトレイアイコンの
            右クリックメニューから。自動起動はインストール時の既定でオンになり、
            起動時はウィンドウを出さずに常駐します。オフにした選択は
            アップグレードでも守られます。
          </p>
          <p className="settings-note">
            パスワードらしい文字列・トークン・秘密鍵・6桁コードは、既定で記録しません。
            追加で除外したいものは1行に1つ書いてください。
          </p>
          <label className="settings-row">
            <input
              type="checkbox"
              checked={patternMode === 'plain'}
              onChange={(e) => setPatternMode(e.target.checked ? 'plain' : 'regex')}
            />
            そのままの文字で除外する（オフで正規表現）
          </label>
          <textarea
            className="patterns-input"
            value={patternsText}
            onChange={(e) => setPatternsText(e.target.value)}
            placeholder={
              patternMode === 'plain' ? '例: 社外秘\n例: 顧客コード' : '例: ^社外秘\n例: 顧客コード.*'
            }
            rows={3}
            aria-label={
              patternMode === 'plain'
                ? '除外する文字列（1行に1つ）'
                : '除外パターン（正規表現、1行に1つ）'
            }
            aria-invalid={badPatterns.length > 0 || undefined}
            aria-describedby={badPatterns.length > 0 ? 'patterns-warning' : undefined}
          />
          {badPatterns.length > 0 && (
            <p className="settings-warning" id="patterns-warning">
              正規表現として読めない行があります: {badPatterns.join(' / ')}
            </p>
          )}
          <div className="settings-group">
            <span className="settings-label">除外するアプリ / ウィンドウ（Windows版で有効）</span>
            <p className="settings-note">
              コピー元の実行ファイル名・ウィンドウタイトルが当たるものは記録しません
              （画像も含む）。
              {patternMode === 'plain'
                ? '部分一致で、大文字小文字は区別しません。'
                : '上の設定と同じく正規表現で照合します（大文字小文字は区別しません）。'}
              Web版はコピー元が分からないため効きません。
            </p>
            {appRules.map((rule) => (
              <div className="app-exclude-row" key={rule.id}>
                <select
                  className="app-exclude-kind"
                  value={rule.kind}
                  onChange={(e) =>
                    setAppRules((prev) =>
                      prev.map((r) =>
                        r.id === rule.id
                          ? { ...r, kind: e.target.value as AppExcludeKind }
                          : r,
                      ),
                    )
                  }
                  aria-label="除外の対象"
                >
                  <option value="app">アプリ名</option>
                  <option value="title">ウィンドウ名</option>
                </select>
                <input
                  className="patterns-input app-exclude-pattern"
                  value={rule.pattern}
                  onChange={(e) =>
                    setAppRules((prev) =>
                      prev.map((r) =>
                        r.id === rule.id ? { ...r, pattern: e.target.value } : r,
                      ),
                    )
                  }
                  placeholder={rule.kind === 'app' ? '例: KeePass.exe' : '例: 銀行'}
                  aria-label={
                    rule.kind === 'app'
                      ? '除外する実行ファイル名'
                      : '除外するウィンドウタイトル'
                  }
                  aria-invalid={badAppRules.includes(rule) || undefined}
                />
                <button
                  type="button"
                  className="app-exclude-remove"
                  onClick={() =>
                    setAppRules((prev) => prev.filter((r) => r.id !== rule.id))
                  }
                  aria-label="この除外ルールを削除"
                  title="削除"
                >
                  ×
                </button>
              </div>
            ))}
            {badAppRules.length > 0 && (
              <p className="settings-warning">
                正規表現として読めないルールがあります:{' '}
                {badAppRules.map((rule) => rule.pattern).join(' / ')}
              </p>
            )}
            <div className="backup-actions">
              <button
                type="button"
                className="queue-button"
                onClick={() => setAppRules((prev) => [...prev, createAppExcludeRule()])}
              >
                ＋ 除外ルールを追加
              </button>
            </div>
          </div>
          <div className="settings-group">
            <span className="settings-label">表示位置（Windows版で有効）</span>
            <div className="position-options" role="radiogroup" aria-label="表示位置">
              {DISPLAY_POSITION_MODES.map((mode) => (
                <label key={mode} className="position-option">
                  <input
                    type="radio"
                    name="display-position"
                    checked={displayPosition === mode}
                    onChange={() => setDisplayPositionMode(mode)}
                  />
                  {DISPLAY_POSITION_LABELS[mode]}
                </label>
              ))}
            </div>
          </div>
          <div className="settings-group">
            <span className="settings-label">ホットキー</span>
            {(['summon', 'fifo', 'lifo'] as const).map((purpose) => (
              <div className="hotkey-row" key={purpose}>
                <span>
                  {purpose === 'summon'
                    ? '呼び出し（代替キー）'
                    : HOTKEY_PURPOSE_LABELS[purpose]}
                </span>
                <kbd className="hotkey-kbd" data-hotkey={purpose}>
                  {capturingHotkey === purpose
                    ? 'キーを押してください…'
                    : hotkeyLabel(hotkeySettings[purpose])}
                </kbd>
                <button
                  type="button"
                  className="queue-button"
                  aria-label={
                    capturingHotkey === purpose
                      ? `${HOTKEY_PURPOSE_LABELS[purpose]}キーの変更を取消`
                      : `${HOTKEY_PURPOSE_LABELS[purpose]}キーを変更`
                  }
                  disabled={
                    hotkeyBusy ||
                    (capturingHotkey !== null && capturingHotkey !== purpose)
                  }
                  onClick={() =>
                    void (capturingHotkey === purpose
                      ? cancelHotkeyCapture()
                      : startHotkeyCapture(purpose))
                  }
                >
                  {capturingHotkey === purpose ? '取消' : '変更'}
                </button>
                {purpose === 'summon' && (
                  <button
                    type="button"
                    className="queue-button"
                    disabled={hotkeyBusy || capturingHotkey !== null}
                    onClick={() => void resetHotkeySettings()}
                  >
                    既定に戻す
                  </button>
                )}
              </div>
            ))}
            <p className="settings-note">
              「変更」を押して、使いたい組み合わせをそのまま押してください（Escで取消）。
              修飾キーは2つ以上（F1〜F12は1つでも可）。
              呼び出しキーはWindows版で有効で、他のアプリと競合する場合は
              登録できず元のキーのままになります。
              FIFO/LIFO開始キーはこのウィンドウ内でのみ有効です。
              「既定に戻す」は3つのキーとCtrl 2回押しを全部既定に戻します。
            </p>
            {hotkeyError && (
              <p className="settings-warning" role="alert">
                {hotkeyError}
              </p>
            )}
            <label className="settings-row">
              <input
                type="checkbox"
                checked={hotkeySettings.doubleCtrlEnabled}
                onChange={(e) =>
                  updateDoubleCtrl({ doubleCtrlEnabled: e.target.checked })
                }
              />
              Ctrl 2回押しで呼び出す
            </label>
            <label className="hotkey-interval">
              <span>2回押しの間隔</span>
              <input
                type="range"
                min={DOUBLE_CTRL_INTERVAL_MIN}
                max={DOUBLE_CTRL_INTERVAL_MAX}
                step={DOUBLE_CTRL_INTERVAL_STEP}
                value={hotkeySettings.doubleCtrlIntervalMs}
                disabled={!hotkeySettings.doubleCtrlEnabled}
                onChange={(e) =>
                  updateDoubleCtrl({ doubleCtrlIntervalMs: Number(e.target.value) })
                }
                aria-label="Ctrl 2回押しとみなす間隔（ミリ秒）"
              />
              <span className="hotkey-interval-value">
                {hotkeySettings.doubleCtrlIntervalMs}ms
              </span>
            </label>
            <p className="settings-note">
              短くすると誤爆が減り、長くするとゆっくり押しても反応します（既定400ms）。
            </p>
          </div>
          <div className="settings-group">
            <span className="settings-label">バックアップ</span>
            <p className="settings-note">
              {isTauri()
                ? '履歴はWindowsの暗号化（DPAPI）で保存されています。'
                : 'Web版の履歴は平文で保存されています（Windows版はDPAPIで暗号化）。'}
              パスフレーズを入れると、書き出すファイルを暗号化します。
              {!backupPassphrase && ' 空のまま書き出すと平文JSONになります。'}
            </p>
            <input
              className="patterns-input"
              type="password"
              name="backup-passphrase"
              autoComplete="new-password"
              value={backupPassphrase}
              onChange={(e) => setBackupPassphrase(e.target.value)}
              placeholder="パスフレーズ（任意）"
              aria-label="バックアップのパスフレーズ（任意）"
            />
            <div className="backup-actions">
              <button type="button" className="queue-button" onClick={() => void exportBackup()}>
                書き出す
              </button>
              <button
                type="button"
                className="queue-button"
                onClick={() => fileInputRef.current?.click()}
              >
                読み込む
              </button>
              <input
                ref={fileInputRef}
                type="file"
                accept="application/json,.json"
                hidden
                aria-label="バックアップファイルを選ぶ"
                onChange={(e) => {
                  const file = e.target.files?.[0]
                  if (file) void importBackup(file)
                  e.target.value = ''
                }}
              />
            </div>
          </div>
          <div className="settings-group">
            <span className="settings-label">FIFO/LIFO（クリボー式）</span>
            <p className="settings-note">
              モードを開始してから順にコピーするとキューに集まり、
              貼り付け先でCtrl+Vを押すたびに1件ずつ貼れます（Windows版）。
              Ctrl+Shift+Zで1件戻す、Escで終了。Web版はEnterで進めます。
            </p>
            <div className="backup-actions">
              <button
                type="button"
                className="queue-button"
                onClick={() => startCollectQueue('fifo')}
              >
                FIFO開始（コピーで集める）
              </button>
              <button
                type="button"
                className="queue-button"
                onClick={() => startCollectQueue('lifo')}
              >
                LIFO開始
              </button>
            </div>
          </div>
          <div className="settings-group">
            <span className="settings-label">キー操作一覧</span>
            <dl className="key-list">
              {hotkeySettings.doubleCtrlEnabled ? (
                <div>
                  <dt>Ctrl 2回押し</dt>
                  <dd>呼び出し（代替 {hotkeyLabel(hotkeySettings.summon)}）</dd>
                </div>
              ) : (
                <div>
                  <dt>{hotkeyLabel(hotkeySettings.summon)}</dt>
                  <dd>呼び出し</dd>
                </div>
              )}
              <div><dt>↑↓ / Enter</dt><dd>選んで貼り付け（設定でコピーのみに変更可）</dd></div>
              <div><dt>Alt+Enter / Alt+クリック</dt><dd>自動貼り付けを逆転</dd></div>
              <div><dt>Alt+1〜9・a〜z</dt><dd>その行を即選択</dd></div>
              <div><dt>Ctrl/Shift+クリック</dt><dd>まとめ選択（行の＋ボタン、Ctrl+Spaceでも）</dd></div>
              <div><dt>PageUp/PageDown</dt><dd>10件ずつ移動（Home/Endで先頭/末尾）</dd></div>
              <div><dt>F2</dt><dd>カーソル行を定型文として編集</dd></div>
              <div><dt>Ctrl+,</dt><dd>設定の開閉</dd></div>
              <div><dt>Tab</dt><dd>新しい順 / よく使う順 / 定型文</dd></div>
              <div><dt>Ctrl+P</dt><dd>定型文にピン留め</dd></div>
              <div><dt>編集ボタン / 定型文ビュー</dt><dd>定型文の追加・編集・CSV入出力</dd></div>
              <div><dt>Delete</dt><dd>行を削除（検索が空のとき）・Ctrl+Zで元に戻す</dd></div>
              <div><dt>Ctrl+Shift+X</dt><dd>監視の一時停止</dd></div>
              <div><dt>{hotkeyLabel(hotkeySettings.fifo)}</dt><dd>FIFO開始（コピーで集める）</dd></div>
              <div><dt>{hotkeyLabel(hotkeySettings.lifo)}</dt><dd>LIFO開始（コピーで集める）</dd></div>
              <div><dt>Ctrl+V（モード中）</dt><dd>キューの次を1件貼る（Windows版）</dd></div>
              <div><dt>Ctrl+Shift+Z</dt><dd>キューを1件戻す</dd></div>
              <div><dt>Esc</dt><dd>クリア → 閉じる</dd></div>
            </dl>
          </div>
        </div>
      )}

      {sortMode === 'snippets' && !editingId && (
        <div className="snippet-actions">
          <button type="button" className="snippet-add" onClick={startNewSnippet}>
            ＋ 定型文を追加
          </button>
          <button
            type="button"
            className="queue-button"
            onClick={() => csvInputRef.current?.click()}
            title="グループ名,メモ,本文 のCSVを取り込みます（UTF-8 / Shift_JIS）"
          >
            CSV取り込み
          </button>
          {pinnedCount > 0 && (
            <button type="button" className="queue-button" onClick={exportCsv}>
              CSV書き出し
            </button>
          )}
          <input
            ref={csvInputRef}
            type="file"
            accept=".csv,text/csv"
            hidden
            aria-label="定型文CSVファイルを選ぶ"
            onChange={(e) => {
              const file = e.target.files?.[0]
              if (file) void importCsv(file)
              e.target.value = ''
            }}
          />
        </div>
      )}

      {editingId && (
        <div className="snippet-editor" ref={editorRef}>
          <div className="snippet-editor-row">
            <input
              className="snippet-field"
              type="text"
              placeholder="グループ（例: 連絡）"
              value={editGroup}
              onChange={(e) => { setEditGroup(e.target.value); setDiscardArmed(false) }}
              onKeyDown={(e) => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) saveEditing() }}
              list="snippet-groups"
              aria-label="定型文のグループ"
            />
            <datalist id="snippet-groups">
              {snippetGroups(items).map((group) => (
                <option key={group} value={group} />
              ))}
            </datalist>
            <input
              className="snippet-field"
              type="text"
              placeholder="メモ（検索対象）"
              value={editNote}
              onChange={(e) => { setEditNote(e.target.value); setDiscardArmed(false) }}
              onKeyDown={(e) => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) saveEditing() }}
              aria-label="定型文のメモ"
            />
          </div>
          <textarea
            ref={editTextRef}
            className="snippet-body"
            placeholder="定型文の本文（Ctrl+Enterで保存）"
            value={editText}
            onChange={(e) => { setEditText(e.target.value); setDiscardArmed(false) }}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) saveEditing()
            }}
            rows={4}
            aria-label="定型文の本文"
          />
          <p className="snippet-macro-help">
            マクロは貼る時に展開: {'{{date}}'} {'{{date+1d:yyyy/MM/dd HH:mm}}'}{' '}
            {'{{clipboard}}'} {'{{fifo}}'} {'{{fifo:rest}}'}
          </p>
          <div className="snippet-editor-row">
            <button type="button" className="snippet-save" onClick={saveEditing}>
              {editingId === 'new' ? '定型文を追加' : '定型文を保存'}
            </button>
            <button type="button" className="snippet-cancel" onClick={closeEditor}>
              編集をやめる
            </button>
            {editingId !== 'new' && (
              <button
                type="button"
                className="snippet-delete"
                onClick={deleteEditing}
                title="この定型文を削除します（元に戻せます）"
              >
                定型文を削除
              </button>
            )}
          </div>
        </div>
      )}

      <ul
        className="history-list"
        ref={listRef}
        id="history-listbox"
        role="listbox"
        aria-label="履歴"
        aria-multiselectable="true"
      >
        {visible.map((item, index) => {
          const showGroupHeader =
            sortMode === 'snippets' &&
            (index === 0 || (visible[index - 1].group ?? '') !== (item.group ?? ''))
          const lines = item.text.split('\n').length
          return (
            <li key={item.id} role="presentation">
              {showGroupHeader && (
                <div className="group-header" aria-hidden="true">
                  {item.group || 'グループなし'}
                </div>
              )}
              <div
                className={[
                  'history-item',
                  selected.has(item.id) ? 'selected' : '',
                  index === safeCursor ? 'cursor' : '',
                  item.pinned ? 'pinned' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                onClick={(e) => handleItemClick(e, item, index)}
                onMouseEnter={() => {
                  const actionsWereVisible =
                    index === safeCursor || item.pinned || selected.has(item.id)
                  setCursor(index)
                  window.clearTimeout(guardTimer.current)
                  if (actionsWereVisible) {
                    guardRef.current = null
                    setGuardedActionsId(null)
                  } else {
                    // 出現したばかりの×/✎を即クリックで踏まないよう短く無効化する。
                    // Reactの再描画がmousedownに間に合わないことがあるためrefでも持つ。
                    guardRef.current = { id: item.id, until: Date.now() + 300 }
                    setGuardedActionsId(item.id)
                    guardTimer.current = window.setTimeout(
                      () => setGuardedActionsId(null),
                      300,
                    )
                  }
                }}
                onMouseLeave={() => {
                  window.clearTimeout(guardTimer.current)
                  guardRef.current = null
                  setGuardedActionsId(null)
                }}
                title={item.kind === 'image' ? '画像' : item.text}
                id={`history-option-${item.id}`}
                role="option"
                aria-selected={selected.has(item.id)}
                aria-posinset={index + 1}
                aria-setsize={visible.length}
                aria-label={
                  item.kind === 'image'
                    ? `画像 ${item.imageWidth}×${item.imageHeight}`
                    : [item.group, item.note, item.text.split('\n')[0]]
                        .filter(Boolean)
                        .join('、') + (item.pinned ? '（定型文）' : '')
                }
              >
                <span className="quick-key" title={`Alt+${quickKeyForIndex(index)} で即選択`} aria-hidden="true">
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
                    <span className="item-text">
                      <Highlighted text={item.text.split('\n')[0]} query={query} />
                    </span>
                  )}
                  {index === safeCursor && lines > 1 && (
                    <span className="item-preview">
                      {item.text.split('\n').slice(1, 3).join('\n')}
                    </span>
                  )}
                  {(item.note || (item.group && sortMode !== 'snippets')) && (
                    <span className="item-note">
                      <Highlighted
                        text={[item.group, item.note].filter(Boolean).join(' · ')}
                        query={query}
                      />
                    </span>
                  )}
                </span>
                <span className="item-meta">
                  {item.pinned && (
                    <span className="pinned-mark" title="定型文" aria-hidden="true">
                      <StarIcon filled />
                    </span>
                  )}
                  {lines > 1 && <span>{lines}行</span>}
                  <span>{formatRelativeTime(item.copiedAt, now)}</span>
                  {item.useCount > 1 && <span title={`${item.useCount}回使用`}>×{item.useCount}</span>}
                </span>
                <span
                  className={`item-actions${guardedActionsId === item.id ? ' guarded' : ''}`}
                  onClickCapture={(e) => {
                    const guard = guardRef.current
                    if (guard?.id === item.id && Date.now() < guard.until) {
                      // 出現直後のアクションクリックは行クリックとして扱う
                      e.stopPropagation()
                      e.preventDefault()
                      handleItemClick(e, item, index)
                    }
                  }}
                >
                  <button
                    type="button"
                    tabIndex={-1}
                    className={`select-button${selected.has(item.id) ? ' on' : ''}`}
                    title={
                      selected.has(item.id)
                        ? 'まとめ選択を外す'
                        : 'まとめ選択に入れる（Ctrl+クリックでも）'
                    }
                    aria-label={`「${item.text.split('\n')[0].slice(0, 20)}」をまとめ選択${
                      selected.has(item.id) ? 'から外す' : 'に入れる'
                    }`}
                    aria-pressed={selected.has(item.id)}
                    onClick={(e) => {
                      e.stopPropagation()
                      anchorRef.current = index
                      toggleSelected(item)
                      searchRef.current?.focus()
                    }}
                  >
                    {selected.has(item.id) ? '✓' : '＋'}
                  </button>
                  <button
                    type="button"
                    tabIndex={-1}
                    className={`pin-button${item.pinned ? ' on' : ''}`}
                    title={item.pinned ? 'ピン留めを外す (Ctrl+P)' : '定型文にピン留め (Ctrl+P)'}
                    aria-label={`「${item.text.split('\n')[0].slice(0, 20)}」のピン留めを${
                      item.pinned ? '外す' : '付ける'
                    }`}
                    onClick={(e) => {
                      e.stopPropagation()
                      setItems((prev) => togglePin(prev, item.id))
                      flash(item.pinned ? 'ピン留めを外しました' : '定型文にピン留めしました')
                      searchRef.current?.focus()
                    }}
                  >
                    <StarIcon filled={item.pinned ?? false} />
                  </button>
                  <button
                    type="button"
                    tabIndex={-1}
                    className="edit-button"
                    title="定型文として編集（F2）"
                    aria-label={`「${item.text.split('\n')[0].slice(0, 20)}」を定型文として編集`}
                    onClick={(e) => {
                      e.stopPropagation()
                      startEditing(item)
                    }}
                  >
                    <EditIcon />
                  </button>
                  <button
                    type="button"
                    tabIndex={-1}
                    className="delete-button"
                    title="この行を削除（Delete・元に戻せます）"
                    aria-label={`「${item.text.split('\n')[0].slice(0, 20)}」を削除`}
                    onClick={(e) => {
                      e.stopPropagation()
                      deleteItem(item)
                    }}
                  >
                    ×
                  </button>
                </span>
                {selected.has(item.id) && (
                  <span
                    className="selected-check"
                    aria-hidden="true"
                    title={`まとめ/FIFOの${selectedOrder.get(item.id)}番目`}
                  >
                    {selectedOrder.get(item.id)}
                  </span>
                )}
              </div>
            </li>
          )
        })}
      </ul>

      {visible.length === 0 && (
        <div className="empty-state">
          {!loaded ? (
            <p>読み込み中…</p>
          ) : query ? (
            <>
              <p>「{query}」に当たるものはありません。</p>
              <p className="empty-hint">Escで検索をクリア</p>
            </>
          ) : (
            <>
              <p>{emptyMessage}</p>
              {items.length === 0 && (
                <p className="empty-keys">
                  {hotkeySettings.doubleCtrlEnabled
                    ? `Ctrl 2回押しで呼び出し（代替: ${hotkeyLabel(hotkeySettings.summon)}）`
                    : `${hotkeyLabel(hotkeySettings.summon)} で呼び出し`}
                  <br />
                  タイプで検索 · ↑↓で選んで Enter で貼り付け
                </p>
              )}
            </>
          )}
        </div>
      )}

      {selected.size > 0 && (
        <div className="join-actions">
          <button
            type="button"
            className="history-join"
            title="Alt+クリックで自動貼り付けを逆転"
            onClick={(e) =>
              void joinSelected(e.altKey ? !autoPasteDefault : autoPasteDefault)
            }
          >
            {selected.size}件をまとめて{autoPasteDefault ? '貼る' : 'コピー'}
          </button>
          <button
            type="button"
            className="history-fifo"
            onClick={() => startSelectedQueue('fifo')}
            title="コピーした順に1件ずつ貼ります。Windows版はCtrl+V、Web版はEnter。Ctrl+Shift+Zで1件戻せます"
          >
            FIFOで1件ずつ貼る
          </button>
          <button
            type="button"
            className="history-fifo"
            onClick={() => startSelectedQueue('lifo')}
            title="コピーと逆順に1件ずつ貼ります"
          >
            LIFO
          </button>
          {selected.size === 1 &&
            (() => {
              const source = items.find((i) => selected.has(i.id))
              return source && source.kind !== 'image' && splitLines(source.text).length > 1 ? (
                <button
                  type="button"
                  className="history-fifo"
                  onClick={startLinesQueue}
                  title="改行区切りのテキストを1行ずつ貼ります"
                >
                  1行ずつ
                </button>
              ) : null
            })()}
          <button
            type="button"
            className="join-clear"
            onClick={() => {
              setSelected(new Set())
              anchorRef.current = null
              searchRef.current?.focus()
            }}
          >
            選択解除
          </button>
        </div>
      )}

      <footer className="status-bar">
        <button
          type="button"
          className="status-sort"
          onClick={() => { cycleSortMode(); searchRef.current?.focus() }}
          title={`Tabまたはクリックで切替（次: ${SORT_LABELS[SORT_MODES[(SORT_MODES.indexOf(sortMode) + 1) % SORT_MODES.length]]}）`}
          aria-label={`並び替え: ${SORT_LABELS[sortMode]}。押すと切り替わります`}
        >
          {SORT_LABELS[sortMode]}
        </button>
        {(paused || !isTauri()) && (
          <span className={`status-watch${paused ? ' paused' : ''}`}>
            {paused ? '監視停止中' : '貼り付けで追加'}
          </span>
        )}
        {showFooterHints && (
          <span
            className="status-hints"
            title="↑↓ 選択 · Enter 貼り付け · Alt+Enter コピーのみ · Alt+数字/文字 即選択 · Ctrl/Shift+クリック まとめ選択 · Tab 並び替え · Esc 閉じる"
          >
            {autoPasteDefault ? 'Enter 貼る' : 'Enter コピー'} · Alt+キー 即選択
          </span>
        )}
        <button
          type="button"
          className="status-settings"
          onClick={() =>
            setShowSettings((prev) => {
              if (prev) searchRef.current?.focus()
              return !prev
            })
          }
          aria-label="除外と監視の設定"
          aria-expanded={showSettings}
          aria-controls="settings-panel"
          aria-keyshortcuts="Control+,"
          title="除外と監視の設定 (Ctrl+,)"
        >
          設定
        </button>
      </footer>
      <div className="visually-hidden" role="status" aria-live="polite">
        {notice}
      </div>
      {notice && (
        <div className="history-notice">
          <span>{notice}</span>
          {undoRemoved && (
            <button type="button" className="notice-undo" onClick={undoDelete}>
              元に戻す
            </button>
          )}
        </div>
      )}
    </main>
  )
}
