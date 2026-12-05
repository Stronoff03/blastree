package pricing

import "math"

func (e *Engine) round(v float64) float64 {
	return math.Round(v*100) / 100
}
