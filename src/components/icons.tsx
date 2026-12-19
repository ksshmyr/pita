/**
 * 線画アイコン。絵文字・記号文字（⌕ ☆ ✎）は機種で描画が変わり
 * 意味も伝わりにくいため、同じ太さのSVGに統一する。
 * 意味は aria-label / title 側で伝え、アイコン自体は装飾として隠す。
 */
function baseProps() {
  return {
    width: 14,
    height: 14,
    viewBox: '0 0 24 24',
    fill: 'none',
    stroke: 'currentColor',
    strokeWidth: 2,
    strokeLinecap: 'round' as const,
    strokeLinejoin: 'round' as const,
    'aria-hidden': true,
    focusable: false,
  }
}

export function SearchIcon() {
  return (
    <svg {...baseProps()}>
      <circle cx="11" cy="11" r="7" />
      <path d="m20 20-3.8-3.8" />
    </svg>
  )
}

export function StarIcon({ filled }: { filled: boolean }) {
  return (
    <svg {...baseProps()} fill={filled ? 'currentColor' : 'none'}>
      <path d="m12 3.5 2.6 5.3 5.9.9-4.3 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8L3.5 9.7l5.9-.9Z" />
    </svg>
  )
}

export function EditIcon() {
  return (
    <svg {...baseProps()}>
      <path d="M16.9 4.1a2.1 2.1 0 0 1 3 3L8.5 18.5 4 20l1.5-4.5Z" />
      <path d="m14.5 6.5 3 3" />
    </svg>
  )
}
