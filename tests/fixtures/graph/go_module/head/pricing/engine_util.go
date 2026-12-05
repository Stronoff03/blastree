package pricing

import "math"

func (e *Engine) round(v float64) float64 {
	return math.Floor(v*100) / 100
}
