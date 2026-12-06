import type { Order } from "./types";

export function priceOf(order: Order): number {
  return order.total;
}

export const discounted = (order: Order, rate: number) => order.total * (1 - rate);
