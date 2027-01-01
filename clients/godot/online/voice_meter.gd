class_name VoiceMeter
extends RefCounted
## Says how loud somebody speaks, out of the samples of a microphone. It keeps none of them, and does not care where they
## come from.

## Time between two numbers, in seconds.
const EVERY := 0.125
## How long somebody still speaks after the last loud moment, so that not every gap between words ends it.
const HOLD := 0.3
## How much louder than the room a voice is, in decibels, and how much louder still at its loudest.
const ABOVE := 9.0
const REACH := 30.0
## The level of the quietest word.
const LEAST := 0.1
## Between these the noise of the room is looked for, in decibels. It rises by RISING a second while nothing is quieter.
const STILL := -65.0
const NOISY := -28.0
const RISING := 1.5

var speaking := false
## The noise of the room, in decibels.
var room := -50.0

var _sum := 0.0
var _count := 0
var _quiet_for := INF


## Listens to the next samples, of which there are `rate` in a second. Returns the level to tell the others now: from 0 to
## 1, and 0 once at the end. Or -1 if there is nothing to tell.
func hear(samples: PackedVector2Array, rate: float) -> float:
	var out := -1.0
	var enough := maxi(1, int(rate * EVERY))
	# Every second sample is enough to know how loud it is.
	for i in range(0, samples.size(), 2):
		var both := samples[i].x + samples[i].y
		_sum += both * both * 0.25
		_count += 2
		if _count >= enough:
			var told := _tell(linear_to_db(sqrt(_sum * 2 / _count)))
			out = told if told >= 0 else out
			_sum = 0
			_count = 0
	return out


func _tell(loud: float) -> float:
	loud = maxf(loud, -100) if is_finite(loud) else -100.0
	room = clampf(loud if loud < room else room + RISING * EVERY, STILL, NOISY)
	var above := loud - room - ABOVE
	_quiet_for = 0.0 if above > 0 else _quiet_for + EVERY
	if _quiet_for > HOLD:
		var ends := speaking
		speaking = false
		return 0.0 if ends else -1.0
	speaking = true
	return snappedf(clampf(lerpf(LEAST, 1.0, above / REACH), LEAST, 1.0), 0.01)
