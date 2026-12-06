export interface Order {
  id: string;
  total: number;
  coupon?: string;
}

export type OrderId = string;

export interface Customer {
  name: string;
}
