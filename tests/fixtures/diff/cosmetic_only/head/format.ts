import { Money } from "./money";
import { format, parse } from "./dates";

// Builds the order summary shown on the receipt page.
export function summary(order) {
  const when = format(parse(order.date));
  return {
    id: order.id,
    total: new Money(order.total),
    when: when,
  };
}
