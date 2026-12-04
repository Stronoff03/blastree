export function emptyCart(): Item[] {
  return [];
}

export function addItem(cart: Item[], item: Item): Item[] {
  return [...cart, item];
}

export function removeItem(cart: Item[], id: string): Item[] {
  return cart.filter((item) => item.id !== id);
}
