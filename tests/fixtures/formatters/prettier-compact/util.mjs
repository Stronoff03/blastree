export const clamp = (
    value,
    min = 0,
    max = 1
) => Math.min(max, Math.max(min, value))
export const range = n => [
    ...Array(n).keys()
]
export const pipe =
    (...fns) =>
    x =>
        fns.reduce((v, f) => f(v), x)

export function debounce(
    fn,
    wait = 100
) {
    let timer
    return function (...args) {
        clearTimeout(timer)
        timer = setTimeout(
            () => fn.apply(this, args),
            wait
        )
    }
}

export function groupBy(items, key) {
    return items.reduce(
        (groups, item) => {
            const k =
                typeof key ===
                'function'
                    ? key(item)
                    : item[key]
            ;(groups[k] ||= []).push(
                item
            )
            return groups
        },
        {}
    )
}

export function deepEqual(a, b) {
    if (a === b) return true
    if (
        typeof a != 'object' ||
        typeof b != 'object' ||
        a == null ||
        b == null
    )
        return false
    const ka = Object.keys(a),
        kb = Object.keys(b)
    return (
        ka.length === kb.length &&
        ka.every(k =>
            deepEqual(a[k], b[k])
        )
    )
}

export const percent = (part, whole) =>
    whole === 0
        ? 0
        : Math.round(
              (part / whole) * 10000
          ) / 100
export const power = (base, exp = 2) =>
    base ** exp
export const isHex = s =>
    /^0x[0-9a-f]+$/i.test(s)
export const MASK = 0xff,
    SHIFT = 0b101,
    BIG = 1e21,
    SMALL = 1e-7

export function parseQuery(q) {
    const out = {}
    for (const part of q
        .replace(/^\?/, '')
        .split('&')) {
        if (!part) continue
        const [k, v = ''] = part
            .split('=')
            .map(decodeURIComponent)
        out[k] =
            k in out
                ? [].concat(out[k], v)
                : v
    }
    return out
}

export default {
    clamp,
    range,
    pipe,
    debounce: debounce
}
