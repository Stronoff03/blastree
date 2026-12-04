import { calculateTax } from "./index";

export function taxReport(amounts: number[]): number[] {
  return amounts.map((a) => calculateTax(a));
}