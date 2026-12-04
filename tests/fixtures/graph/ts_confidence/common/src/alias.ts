import { applyPromo } from "@app/promo";

export function promoPreview(total: number): number {
  return applyPromo(total);
}