export interface Order {
  total: number;
}

export function priceOf(order: Order, rate: number): number {
  return order.total * rate;
}
