# Guardian v1

Use the existing Integrity on EngineState. Authenticate and bind before
dispatch. Supply Intent.session and player from server routing, tick from
simulation, and treat the sequence and requested displacement as untrusted.
Use move_intent for collision and replay checks, give_item for reachable
inventory transfers and prepare_payment with a freshly verified principal.
Teleport and knockback are authorized server operations. Reset external
velocity history on resynchronization. Never grant a client a bypass flag.

register_signal adds an observation-only detector with a unique nonzero ID
and revision. Eight rules total share the registration budget. Drain reviews
privately. Each FIFO holds at most 256 entries, or zero with history off.
Signals cannot change the score, hold, rewards or permissions. Existing
register_rule and register_history_rule callbacks can affect score, so use
those only for trusted policies. Start in observation mode and calibrate
with legitimate jitter, delayed ticks and accessibility input before enforcement.

motion_allowed supports server-provided 2D or 3D velocity and acceleration.
Custom physics must supply elapsed time and limits, account for equipment
and authorized impulses, and handle world collision separately. The built-in
world remains 2D. Combat and reward semantics remain host responsibilities.
