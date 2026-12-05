package pricing

// Engine prices orders.
type Engine struct {
	Rate float64
}

// Total prices one amount.
func (e *Engine) Total(amount float64) float64 {
	return e.round(CalculateTax(amount))
}
