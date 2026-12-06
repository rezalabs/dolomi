/** Severity inferred from a log message, used for the gutter spine. */
export type Severity = 'error' | 'warn' | 'debug' | 'none';

const ERROR = /(?:\b(?:error|err|fatal|panic|exception|traceback|critical|failed|failure)\b)|(?:"(?:level|severity)"\s*:\s*"(?:error|fatal|critical)")|\blevel=(?:error|fatal|critical)\b/i;
const WARN = /(?:\b(?:warn|warning)\b)|(?:"(?:level|severity)"\s*:\s*"warn(?:ing)?")|\blevel=warn(?:ing)?\b/i;
const DEBUG = /(?:\b(?:debug|trace)\b)|(?:"(?:level|severity)"\s*:\s*"(?:debug|trace)")|\blevel=(?:debug|trace)\b/i;

/**
 * Classify a message by the markers operators actually use. Detection is
 * deliberately conservative: an unmarked line stays neutral rather than being
 * tinted on a guess.
 */
export function severityOf(message: string): Severity {
  if (ERROR.test(message)) return 'error';
  if (WARN.test(message)) return 'warn';
  if (DEBUG.test(message)) return 'debug';
  return 'none';
}
