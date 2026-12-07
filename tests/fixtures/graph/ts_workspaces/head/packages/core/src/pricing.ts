export interface Order {
  total: number;
}

export function priceOf(order: Order, rate: number, currency: string): number {
  return currency === "EUR" ? order.total * rate : order.total;
}
