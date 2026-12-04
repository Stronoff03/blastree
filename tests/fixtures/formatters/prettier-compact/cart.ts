import {
    Money,
    formatMoney
} from './money'
import type {
    Item,
    Discount
} from './types'
export * from './types'

export enum Currency {
    USD = 'usd',
    EUR = 'eur',
    TRY = 'try'
}

export interface CartLine {
    item: Item
    quantity: number
    note?: string
}
export type Rule =
    | {kind: 'percent'; value: number}
    | {kind: 'fixed'; value: number}
type Totals = {
    subtotal: number
    discount: number
    total: number
}

const DEFAULT_TAX = 0.18
const MAX_LINES = 0x64
const BIG = 9007199254740993n
const LIMIT = 1e3,
    HALF = 5,
    TINY = 0.5

export class Cart {
    private lines: CartLine[] = []
    readonly currency: Currency
    static count = 0
    constructor(
        currency: Currency = Currency.USD
    ) {
        this.currency = currency
        Cart.count++
    }

    add(
        item: Item,
        quantity = 1
    ): this {
        if (quantity <= 0)
            throw new Error(
                'quantity must be positive, got ' +
                    quantity
            )
        const existing =
            this.lines.find(
                l =>
                    l.item.id ===
                    item.id
            )
        if (existing) {
            existing.quantity +=
                quantity
        } else {
            this.lines.push({
                item,
                quantity
            })
        }
        return this
    }

    remove(id: string) {
        this.lines = this.lines.filter(
            line => line.item.id !== id
        )
    }

    get size(): number {
        return this.lines.reduce(
            (n, l) => n + l.quantity,
            0
        )
    }

    totals(
        rules: Rule[] = [],
        tax: number = DEFAULT_TAX
    ): Totals {
        let subtotal = this.lines
            .map(
                l =>
                    l.item.price *
                    l.quantity
            )
            .reduce((a, b) => a + b, 0)
        let discount = 0
        for (const rule of rules) {
            switch (rule.kind) {
                case 'percent':
                    discount +=
                        (subtotal *
                            rule.value) /
                        100
                    break
                case 'fixed':
                    discount +=
                        rule.value
            }
        }
        discount = Math.min(
            discount,
            subtotal
        )
        const total =
            (subtotal - discount) *
            (1 + tax)
        return {
            subtotal,
            discount,
            total:
                Math.round(
                    total * 100
                ) / 100
        }
    }

    describe(): string {
        const lines = this.lines.map(
            l =>
                `${l.quantity} x ${l.item.name} @ ${formatMoney(l.item.price as Money)}`
        )
        return lines.length
            ? lines.join('\n')
            : '(empty cart)'
    }

    async checkout(
        pay: (
            amount: number
        ) => Promise<boolean>
    ): Promise<{
        ok: boolean
        reason?: string
    }> {
        if (
            this.lines.length >
            MAX_LINES
        )
            return {
                ok: false,
                reason: 'too many lines'
            }
        try {
            const ok = await pay(
                this.totals().total
            )
            return ok
                ? {ok}
                : {
                      ok,
                      reason: 'payment declined'
                  }
        } catch (e) {
            return {
                ok: false,
                reason:
                    (e as Error)
                        ?.message ??
                    'unknown'
            }
        }
    }
}

export function applyDiscount(
    price: number,
    discount?: Discount
): number {
    if (!discount) return price
    return discount.kind === 'percent'
        ? price *
              (1 - discount.value / 100)
        : Math.max(
              0,
              price - discount.value
          )
}

export const isFree = (
    line: CartLine
) => line.item.price === 0
export const label = (c: Cart) =>
    c.size > 0
        ? `${c.size} item${c.size === 1 ? '' : 's'}`
        : 'empty'
const config = {
    endpoint: '/api/cart',
    retries: 3,
    timeout: LIMIT * HALF
}
export function overflow(n: bigint) {
    return n > BIG || TINY > 1
}
export default config
