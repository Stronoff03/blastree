import { calculateTax } from "./tax";

export function applyPromo(total: number): number {
  return total - calculateTax(total) / 2;
}