export function Mark({ size = 'small' }: { size?: 'small' | 'large' }) {
  return <span className={'brand-mark ' + size} aria-hidden="true"><svg viewBox="0 0 24 24" fill="none">
    <path d="M6.5 5v14m0-7L16 5m-9.5 7L16 19m2-7h2" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"/>
  </svg></span>
}
