package models

type Order struct {
	ID     string
	Total  float64
	Coupon string
}

type OrderID string

type Customer struct {
	Name string
}
