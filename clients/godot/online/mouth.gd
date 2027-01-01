class_name Mouth
extends RefCounted
## Makes a mouth talk, out of the few numbers about a voice that come over the network. They say how loud somebody is,
## about eight times a second. What the mouth does in between is made up: syllables of different lengths and shapes, so
## that it looks like talking and not like a pump. Knows nothing about who the mouth belongs to.

## Without a new number for this long, in seconds, the mouth closes.
const SILENCE := 1.0
## How quickly it opens and closes: the part of the way that is left after a second is e to the power of minus this.
const OPENING := 28.0
const CLOSING := 11.0
## How quickly one shape becomes another.
const TURNING := 14.0
## Lengths of a syllable, in seconds.
const SHORTEST := 0.11
const LONGEST := 0.27
## Shapes of the vowels: parts of aa, oh and ee.
const VOWELS: Array[Vector3] = [Vector3(1, 0, 0), Vector3(0.75, 0, 0.35), Vector3(0.15, 0.85, 0), Vector3(0.1, 0, 0.9), Vector3(0.45, 0.5, 0), Vector3(0.3, 0.1, 0.45)]

## How far the mouth is open, from 0 to 1. For characters with a jaw.
var open := 0.0
## How much of each shape shows, each from 0 to 1: x is aa, y is oh, z is ee. For characters with such shapes.
var shapes := Vector3.ZERO

var _level := 0.0
var _heard := INF
var _vowel := VOWELS[0]
var _mix := VOWELS[0]
var _strength := 1.0
var _length := 0.2
var _at := 0.0
var _chance := RandomNumberGenerator.new()


## With a `luck`, it always talks in the same way.
func _init(luck := 0) -> void:
	if luck:
		_chance.seed = luck


## Somebody speaks this loud now, from 0 to 1.
func hear(level: float) -> void:
	_level = clampf(level, 0, 1) if is_finite(level) else 0.0
	_heard = 0


func is_talking() -> bool:
	return _level > 0 and _heard < SILENCE


## Goes on by this many seconds. Call it at every frame, then read `open` or `shapes`.
func step(delta: float) -> void:
	_heard += delta
	var wanted := 0.0
	if is_talking():
		_at += delta
		if _at >= _length:
			_next_syllable()
		# Quiet words still open the mouth far enough to be seen.
		wanted = lerpf(0.3, 1.0, sqrt(_level)) * _strength * lerpf(0.25, 1.0, sin(PI * _at / _length))
	elif not open:
		return
	open = lerpf(wanted, open, exp(-delta * (OPENING if wanted > open else CLOSING)))
	if open < 0.005 and not wanted:
		open = 0
	_mix = _vowel.lerp(_mix, exp(-delta * TURNING))
	shapes = _mix * open


func _next_syllable() -> void:
	_at = 0
	_length = _chance.randf_range(SHORTEST, LONGEST)
	_strength = _chance.randf_range(0.55, 1.0)
	var before := _vowel
	while _vowel == before:
		_vowel = VOWELS[_chance.randi() % VOWELS.size()]
