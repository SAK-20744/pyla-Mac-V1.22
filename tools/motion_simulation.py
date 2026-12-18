"""Standalone synthetic geometry experiments; no game input or capture."""
import math
from dataclasses import dataclass

@dataclass(frozen=True)
class Body:
    x: float
    y: float
    vx: float = 0
    vy: float = 0
    radius: float = 0.5

    def advance(self, dt):
        if dt < 0:
            raise ValueError("negative time step")
        return Body(self.x + self.vx * dt, self.y + self.vy * dt,
                    self.vx, self.vy, self.radius)

def separation(a, b):
    return math.hypot(a.x - b.x, a.y - b.y) - a.radius - b.radius

def simulate(a, b, duration=2.0, step=0.05):
    """Return sampled positions and signed clearance in synthetic units."""
    if not math.isfinite(duration) or not math.isfinite(step) or duration < 0 or step <= 0:
        raise ValueError("invalid time interval")
    if duration / step > 100000:
        raise ValueError("too many samples")
    times = [i * step for i in range(int(duration / step) + 1)]
    if times[-1] < duration:
        times.append(duration)
    return [(t, a.advance(t), b.advance(t),
             separation(a.advance(t), b.advance(t))) for t in times]

if __name__ == "__main__":
    import unittest

    class SimulationTests(unittest.TestCase):
        def test_motion(self):
            self.assertEqual(Body(0, 0, 2, 3).advance(2), Body(4, 6, 2, 3))

        def test_contact(self):
            samples = simulate(Body(0, 0, 1), Body(2, 0), 1, 0.25)
            self.assertAlmostEqual(samples[-1][3], 0)

        def test_invalid_step(self):
            with self.assertRaises(ValueError):
                simulate(Body(0, 0), Body(1, 1), step=0)

    unittest.main()
