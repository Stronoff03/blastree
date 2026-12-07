package legacy

import "example.com/shop/models"

func Find(id models.OrderID) string {
	return string(id)
}
