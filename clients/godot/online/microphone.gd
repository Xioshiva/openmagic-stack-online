class_name Microphone
extends Node
## Tells the others how loud the player speaks, so that the mouth of their character moves. Off until somebody turns it on.
## No sound leaves the program, and none is kept: only a number from 0 to 1, about eight times a second while somebody
## speaks. It reads the microphone directly, so nothing of it can be heard here either.

## The player speaks this loud now. For a small sign, and for the mouth of their own character.
signal level_changed(level: float)
signal turned(on: bool)

const SETTING := "audio/driver/enable_input"
## Without a single sample for this long, in seconds, something is wrong.
const NOTHING := 4.0

var client: OnlineClient
var meter := VoiceMeter.new()
var is_on := false
## Why there is no voice, in words for the player, or "".
var problem := ""

var _waited := 0.0


func _ready() -> void:
	set_process(is_on)


func turn_on() -> bool:
	if is_on:
		return true
	problem = ""
	if not ProjectSettings.get_setting(SETTING, false):
		problem = "This program was made without a microphone: the project setting %s is off." % SETTING
	elif AudioServer.set_input_device_active(true) != OK:
		problem = "The microphone does not start. Is one connected, and may this program use it?"
	if problem:
		push_warning(problem)
		return false
	meter = VoiceMeter.new()
	_waited = 0
	# What it heard before is nobody's business.
	_samples()
	is_on = true
	set_process(true)
	turned.emit(true)
	return true


func turn_off() -> void:
	if not is_on:
		return
	is_on = false
	set_process(false)
	AudioServer.set_input_device_active(false)
	if meter.speaking:
		_tell(0)
	turned.emit(false)


func _exit_tree() -> void:
	turn_off()


func _process(delta: float) -> void:
	var samples := _samples()
	_waited = 0.0 if samples else _waited + delta
	if _waited > NOTHING:
		problem = "Nothing comes from the microphone. May this program use it?"
		turn_off()
		return
	var level := meter.hear(samples, AudioServer.get_input_mix_rate())
	if level >= 0:
		_tell(level)


func _samples() -> PackedVector2Array:
	var ready := AudioServer.get_input_frames_available()
	return AudioServer.get_input_frames(ready) if ready > 0 else PackedVector2Array()


func _tell(level: float) -> void:
	level_changed.emit(level)
	if client and client.status == OnlineClient.Status.SEATED and client.room:
		client.tell({"type": "voice", "level": level})
