package pricing

import "example.com/shop/models"

type Quote struct {
	Order models.Order
	Rate  float64
}

func Discounted(q Quote) float64 {
	return PriceOf(q.Order) * (1 - q.Rate)
}
