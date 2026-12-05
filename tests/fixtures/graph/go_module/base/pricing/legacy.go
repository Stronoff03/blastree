package pricing

// LegacyTotal is the old total.
func LegacyTotal(amount float64) float64 {
	return CalculateTax(amount)
}
