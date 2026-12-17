import { useId } from "react"

export function RdpLogo({ className = "size-5" }: { className?: string }) {
  const uid = useId().replace(/:/g, "")
  const orangeId = `rdp-o-${uid}`
  const darkId = `rdp-d-${uid}`

  return (
    <svg
      viewBox="0 0 24 24"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={orangeId} x2=".35" y2="1">
          <stop stopColor="#ffac49" />
          <stop offset="1" stopColor="#ff621b" />
        </linearGradient>
        <linearGradient id={darkId} x2=".25" y2="1">
          <stop stopColor="#373c4b" />
          <stop offset="1" stopColor="#15171d" />
        </linearGradient>
      </defs>
      <rect x="1" y="1" width="22" height="22" rx="5" fill={`url(#${orangeId})`} />
      <rect x="3.5" y="3.5" width="17" height="17" rx="3" fill={`url(#${darkId})`} />
      <path d="M7 7 19 12 14 14 12 19z" fill="#fff" />
    </svg>
  )
}
