/**
 * Counts must not grow; timings may reach 1.5 times the baseline plus two 60 Hz
 * frames. Other work on the machine only ever adds time, so the fastest run counts.
 */
export function compare(baseline, report) {
  if (baseline.subscriptions !== report.subscriptions) return ['different number of subscriptions']
  return Object.entries(baseline.metrics).flatMap(([name, expected]) => {
    const timing = name.endsWith('_ms')
    const value = report.metrics[name]?.[timing ? 'min' : 'max']
    const limit = timing ? expected.min * 1.5 + 34 : expected.max
    return value <= limit ? [] : [`${name}: ${value} > ${Math.round(limit * 10) / 10}`]
  })
}
