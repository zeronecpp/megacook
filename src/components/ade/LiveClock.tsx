import { memo, useEffect, useState } from "react";
import { formatCountdownMs, formatDurationMs } from "./config";

interface LiveElapsedProps {
  startedAtMs: number;
  endedAtMs: number | null;
  active: boolean;
  className?: string;
}

/**
 * Isolated elapsed-duration clock that only mounts an interval while `active` is true,
 * preventing 500ms/1s timer ticks from re-rendering IssuePeek, IssueThread, or IssueLogsView.
 */
export const LiveElapsed = memo(function LiveElapsed({
  startedAtMs,
  endedAtMs,
  active,
  className,
}: LiveElapsedProps) {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [active]);

  return (
    <span className={className}>
      {formatDurationMs(startedAtMs, active ? now : endedAtMs)}
    </span>
  );
});

interface LiveQuotaCountdownProps {
  resumeAtMs: number;
  className?: string;
}

export const LiveQuotaCountdown = memo(function LiveQuotaCountdown({
  resumeAtMs,
  className,
}: LiveQuotaCountdownProps) {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    setNow(Date.now());
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [resumeAtMs]);

  return (
    <span className={className}>{formatCountdownMs(resumeAtMs, now)}</span>
  );
});
