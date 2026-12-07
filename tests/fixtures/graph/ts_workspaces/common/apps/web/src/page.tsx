import { useState } from "react";
import { PriceTag } from "@acme/ui";
import { priceOf } from "@acme/core";
import { label } from "@/lib/format";

export default function Page() {
  const [order] = useState({ total: 10 });
  return <p title={label(priceOf(order, 2))}>{PriceTag(order)}</p>;
}
