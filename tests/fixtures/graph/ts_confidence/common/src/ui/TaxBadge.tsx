import { calculateTax } from "../tax";

export function TaxBadge(props: { amount: number }) {
  return <span>{calculateTax(props.amount)}</span>;
}