import { cartTotal } from "./totals";

export function checkout(cart: Cart): Order {
  const total = cartTotal(cart);
  return { items: cart.items, total };
}
