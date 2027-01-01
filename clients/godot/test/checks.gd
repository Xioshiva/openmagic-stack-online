class_name Checks
extends Node
## What all tests need.

var checked := 0
var failed := 0


func check(good: bool, what: String) -> bool:
	checked += 1
	if not good:
		failed += 1
		printerr("FAILED: ", what)
	return good


## Waits until this is true. Fails after some seconds.
func until(what: Callable, name: String, seconds := 10.0) -> bool:
	var end := Time.get_ticks_msec() + int(seconds * 1000)
	while not what.call():
		if Time.get_ticks_msec() > end:
			return check(false, "waited too long for: " + name)
		await get_tree().process_frame
	return true


func wait(seconds: float) -> void:
	await get_tree().create_timer(seconds).timeout
