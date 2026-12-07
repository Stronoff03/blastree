package pricing

import (
	"testing"

	"example.com/shop/models"
)

func TestPrice(t *testing.T) {
	var o models.Order
	if PriceOf(o) != 0 {
		t.Fatal("price")
	}
}
