export function calculateTax(total: number, rate: number): number {
  const tax = total * rate;
  return Math.round(tax * 100) / 100;
}

export function applyPromo(total: number, code: string): number {
  if (code === "SAVE10") {
    return total * 0.9;
  }
  return total;
}

export function formatPrice(value: number): string {
  return `$${value.toFixed(2)}`;
}
