import { priceOf, type Order } from "@acme/core";

export function PriceTag(order: Order): string {
  return String(priceOf(order, 1));
}
