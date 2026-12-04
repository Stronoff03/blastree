export function checkout(cart: Cart): Order {
  const total = cartTotal(cart);
  return { items: cart.items, total };
}

function cartTotal(cart: Cart): number {
  let sum = 0;
  for (const item of cart.items) {
    sum += item.price * item.quantity;
  }
  if (sum > 100) {
    sum = sum * 0.95;
  }
  return sum;
}
