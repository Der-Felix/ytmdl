import assert from 'node:assert/strict'
import { test } from 'node:test'
import { compare } from './compare.mjs'

const report = (ms, count) => ({
  subscriptions: 1000,
  metrics: { load_ms: { min: ms, max: ms * 10 }, list_requests: { min: 0, max: count } },
})

test('tolerates timing noise and improvements', () => {
  assert.deepEqual(compare(report(100, 3), report(184, 2)), [])
})
test('reports slower timings, extra requests and missing metrics', () => {
  assert.equal(compare(report(100, 3), report(185, 4)).length, 2)
  assert.equal(compare(report(100, 3), { subscriptions: 1000, metrics: {} }).length, 2)
})
