export function Mark({ className }: { className?: string }) {
  return (
    <svg
      aria-hidden="true"
      width="24"
      height="24"
      viewBox="0 0 32 32"
      className={className}
      fill="currentColor"
    >
      <path d="M0 26 10 6h6L6 26zm10 0L20 6h6L16 26zm10 0 7-14 3 6-4 8z" />
    </svg>
  );
}
