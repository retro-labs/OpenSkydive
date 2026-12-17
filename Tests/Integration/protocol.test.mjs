// SPDX-License-Identifier: GPL-3.0-only
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const load = name => JSON.parse(readFileSync(new URL('../../protocol/' + name, import.meta.url), 'utf8'))
const schema = load('openskydive.schema.json')
const samples = load('samples.json')

// The subset of JSON Schema 2020-12 that the protocol file uses. An unknown keyword fails the
// run so the schema cannot grow past what this check enforces.
const types = {
  string: v => typeof v === 'string', number: v => typeof v === 'number', boolean: v => typeof v === 'boolean',
  array: Array.isArray, object: v => v !== null && typeof v === 'object' && !Array.isArray(v)
}
const keywords = {
  $ref: (v, name) => accepts(v, schema.$defs[name.replace('#/$defs/', '')]),
  type: (v, name) => types[name](v),
  const: (v, expected) => v === expected,
  enum: (v, options) => options.includes(v),
  minimum: (v, bound) => typeof v !== 'number' || v >= bound,
  maximum: (v, bound) => typeof v !== 'number' || v <= bound,
  minLength: (v, bound) => typeof v !== 'string' || [...v].length >= bound,
  maxLength: (v, bound) => typeof v !== 'string' || [...v].length <= bound,
  minItems: (v, bound) => !Array.isArray(v) || v.length >= bound,
  uniqueItems: (v, unique) => !unique || !Array.isArray(v) || new Set(v.map(item => JSON.stringify(item))).size === v.length,
  maxItems: (v, bound) => !Array.isArray(v) || v.length <= bound,
  pattern: (v, source) => typeof v !== 'string' || new RegExp(source).test(v),
  required: (v, names) => !types.object(v) || names.every(name => name in v),
  properties: (v, rules) => !types.object(v) || Object.entries(rules).every(([k, rule]) => !(k in v) || accepts(v[k], rule)),
  additionalProperties: (v, allowed, rule) => allowed || !types.object(v) || Object.keys(v).every(k => k in (rule.properties || {})),
  dependentRequired: (v, map) => !types.object(v) || Object.entries(map).every(([k, names]) => !(k in v) || names.every(name => name in v)),
  items: (v, rule) => !Array.isArray(v) || v.every(item => accepts(item, rule)),
  allOf: (v, rules) => rules.every(rule => accepts(v, rule)),
  oneOf: (v, rules) => rules.filter(rule => accepts(v, rule)).length === 1,
  if: (v, condition, rule) => !accepts(v, condition) || accepts(v, rule.then),
  then: () => true, description: () => true
}
function accepts(value, rule) {
  return Object.entries(rule).every(([keyword, argument]) => {
    assert.ok(keyword in keywords, `Unsupported schema keyword ${keyword}`)
    return keywords[keyword](value, argument, rule)
  })
}

for (const [name, cases] of Object.entries(samples)) {
  test(`protocol samples agree with the ${name} schema`, () => {
    for (const { valid, value } of cases) {
      assert.equal(accepts(value, schema.$defs[name]), valid, JSON.stringify(value))
    }
  })
}
