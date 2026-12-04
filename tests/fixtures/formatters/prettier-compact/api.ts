import * as http from './http'
import {retry, sleep} from './timing'

export function parse(
    input: string
): number
export function parse(
    input: number
): number
export function parse(
    input: string | number
): number {
    return typeof input === 'number'
        ? input
        : Number.parseFloat(input)
}

const ROUTE_PATTERN =
    /^\/api\/(\w+)\/?$/i
export const routes: Record<
    string,
    string
> = {
    users: '/api/users',
    orders: '/api/orders',
    items: '/api/items'
}

export async function fetchJson<T>(
    path: string,
    {
        retries = 3,
        delay = 100
    }: {
        retries?: number
        delay?: number
    } = {}
): Promise<T> {
    let lastError: unknown
    for (
        let attempt = 0;
        attempt < retries;
        attempt++
    ) {
        try {
            const response =
                await http.get(path, {
                    headers: {
                        'Accept':
                            'application/json',
                        'X-Attempt':
                            String(
                                attempt
                            )
                    }
                })
            if (
                response.status >= 500
            ) {
                lastError = new Error(
                    `server error ${response.status}`
                )
                await sleep(
                    delay * 2 ** attempt
                )
                continue
            }
            if (!(
                response.status >=
                    200 &&
                response.status < 300
            ))
                throw new Error(
                    'request failed: ' +
                        response.status
                )
            return (await response.json()) as T
        } catch (error) {
            lastError = error
        }
    }
    throw lastError
}

export function matchRoute(
    url: string
): string | null {
    const match =
        ROUTE_PATTERN.exec(url)
    return match
        ? match[1]!.toLowerCase()
        : null
}

export function summarize(
    values: number[]
):
    | {
          min: number
          max: number
          mean: number
      }
    | undefined {
    if (values.length === 0) return
    let min = Infinity,
        max = -Infinity,
        sum = 0
    outer: for (const v of values) {
        if (Number.isNaN(v))
            continue outer
        min = Math.min(min, v)
        max = Math.max(max, v)
        sum += v
    }
    return {
        min,
        max,
        mean: sum / values.length
    }
}

export const withRetry = <T>(
    fn: () => Promise<T>
) => retry(fn, {attempts: 3})
export const compose =
    (
        ...fns: Array<
            (x: number) => number
        >
    ) =>
    (x: number) =>
        fns.reduceRight(
            (acc, f) => f(acc),
            x
        )

export class ApiError extends Error {
    constructor(
        public readonly status: number,
        message: string
    ) {
        super(message)
        this.name = 'ApiError'
    }
    get retryable() {
        return (
            this.status === 429 ||
            this.status >= 500
        )
    }
    toJSON() {
        return {
            status: this.status,
            message: this.message,
            retryable: this.retryable
        }
    }
}

export function describeError(
    e: unknown
): string {
    if (e instanceof ApiError)
        return `api error ${e.status}: ${e.message}`
    else if (e instanceof Error)
        return e.message
    else
        return (
            'unknown error: ' +
            String(e)
        )
}
