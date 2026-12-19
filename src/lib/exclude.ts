/**
 * 除外ルール: パスワード等を履歴に残さないための既定判定。
 *
 * 土台は CopyQ の「secret 形式の既定無視」。ただし Tauri の
 * clipboard-manager プラグインは Windows の
 * ExcludeClipboardContentFromMonitorProcessing 等の形式情報を
 * 渡してくれないため、ここでは文字列側のヒューリスティックで守る。
 * 形式ベースの無視は Rust 側でクリップボード形式を読めるように
 * なった時点で追加する（docs/comparison.md ロードマップ参照）。
 *
 * 方針: 誤って通常のテキストを捨てないこと（偽陽性）を、
 * 秘密を1件拾い損ねることより重く見る。判定は保守的にする。
 * ユーザーが追加した除外パターン（正規表現）もここで評価する。
 */

export type PatternMode = 'plain' | 'regex'

export type ExcludeReason =
  | 'private-key'
  | 'known-token'
  | 'credential-assignment'
  | 'one-time-code'
  | 'password-like'
  | 'user-pattern'

export interface ExcludeDecision {
  excluded: boolean
  reason?: ExcludeReason
}

const KNOWN_TOKEN_PATTERNS: RegExp[] = [
  /\bAKIA[0-9A-Z]{16}\b/, // AWS アクセスキーID
  /\bgh[pousr]_[A-Za-z0-9_]{20,}\b/, // GitHub トークン
  /\bgithub_pat_[A-Za-z0-9_]{20,}\b/,
  /\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}\b/, // OpenAI / Anthropic 系
  /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/, // Slack
  /\bAIza[0-9A-Za-z_-]{35}\b/, // Google APIキー
  /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/, // JWT
  /\bBearer\s+[A-Za-z0-9._~+/=-]{16,}/i,
  /\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b/, // Stripe
  /\bwhsec_[A-Za-z0-9]{16,}\b/, // Stripe webhook
  /\bnpm_[A-Za-z0-9]{30,}\b/, // npm
  /\bSG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}\b/, // SendGrid
  /\bglpat-[A-Za-z0-9_-]{20,}\b/, // GitLab
  /\bhf_[A-Za-z0-9]{30,}\b/, // Hugging Face
  /\bGOCSPX-[A-Za-z0-9_-]{20,}\b/, // Google OAuth クライアントシークレット
]

const CREDENTIAL_ASSIGNMENT =
  /(?:password|passwd|pwd|secret[_-]?key|secret|api[_-]?key|access[_-]?token|auth[_-]?token|private[_-]?key)["']?\s*[:=]\s*\S+/i

/**
 * 単独のトークンがパスワードらしく見えるか。
 * 空白なし・12〜64文字・文字種3種以上・URL/メール/パスでないもの。
 * 英単語だけ、数字だけ、日本語文は対象にしない。
 */
function looksLikePassword(token: string): boolean {
  if (token.length < 12 || token.length > 64) return false
  if (/\s/.test(token)) return false
  if (/^(?:https?:\/\/|www\.)/i.test(token)) return false
  if (/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(token)) return false // メールアドレス
  if (/^[A-Za-z]:\\/.test(token) || token.startsWith('/')) return false // パス
  if (/[぀-ヿ一-鿿]/.test(token)) return false // 日本語を含む
  if (/^(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}$/.test(token)) return false // MACアドレス
  if (/^[0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,}$/.test(token)) return false // IPv6
  if (/^v?\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)*$/i.test(token)) return false // バージョン表記
  const classes = [
    /[a-z]/.test(token),
    /[A-Z]/.test(token),
    /[0-9]/.test(token),
    /[^A-Za-z0-9]/.test(token),
  ].filter(Boolean).length
  if (classes < 3) return false
  // 記号が区切りとして規則的に入るもの（ファイル名・識別子）は除く
  if (/^[A-Za-z0-9]+(?:[-_.][A-Za-z0-9]+)+$/.test(token) && !/[!@#$%^&*+=]/.test(token)) {
    return false
  }
  return true
}

/** ユーザー除外パターン（1行1正規表現）の検証。壊れた行を返す。 */
export function invalidPatterns(patterns: string[]): string[] {
  return patterns.filter((pattern) => {
    if (!pattern.trim()) return false
    try {
      new RegExp(pattern)
      return false
    } catch {
      return true
    }
  })
}

/**
 * テキストを履歴から除外すべきか判定する。
 * userPatterns はユーザーが追加した除外条件。既定は従来どおり正規表現、
 * 'plain' では「含む文字列」として大文字小文字を区別せず部分一致で見る
 * （正規表現を知らなくても書ける平文モード）。
 */
export function checkExcluded(
  text: string,
  userPatterns: string[] = [],
  patternMode: PatternMode = 'regex',
): ExcludeDecision {
  const trimmed = text.trim()
  if (!trimmed) return { excluded: true }

  for (const pattern of userPatterns) {
    if (!pattern.trim()) continue
    if (patternMode === 'plain') {
      if (text.toLowerCase().includes(pattern.trim().toLowerCase())) {
        return { excluded: true, reason: 'user-pattern' }
      }
      continue
    }
    try {
      if (new RegExp(pattern).test(text)) return { excluded: true, reason: 'user-pattern' }
    } catch {
      // 壊れたパターンは無視する（設定画面で警告する）
    }
  }

  if (/-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----/.test(text)) {
    return { excluded: true, reason: 'private-key' }
  }
  if (KNOWN_TOKEN_PATTERNS.some((pattern) => pattern.test(text))) {
    return { excluded: true, reason: 'known-token' }
  }
  if (CREDENTIAL_ASSIGNMENT.test(text)) {
    return { excluded: true, reason: 'credential-assignment' }
  }
  // ワンタイムコードらしい6桁数字単独
  if (/^[0-9０-９]{6}$/.test(trimmed)) {
    return { excluded: true, reason: 'one-time-code' }
  }
  if (looksLikePassword(trimmed)) {
    return { excluded: true, reason: 'password-like' }
  }
  return { excluded: false }
}
