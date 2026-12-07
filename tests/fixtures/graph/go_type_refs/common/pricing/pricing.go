package pricing

import "example.com/shop/models"

func PriceOf(o models.Order) float64 {
	return o.Total
}
