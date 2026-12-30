"""One orbit, light, passes and a day in service, for one satellite or a fleet.

Numbers in, numbers out. Each function takes keyword arguments, or one dict,
and returns a dict of numbers and lists. A wrong input raises ``ValueError`` with one sentence that
names it, a defect of this package ``RuntimeError``. Angles in degrees, lengths in km, times in
seconds from the epoch, unless the name says otherwise. An epoch is UTC, ``"2027-03-21T12:00:00Z"``.

THE ORBIT, the same inputs in ``orbit``, ``track``, ``compare_models`` and ``day``:

    altitude_km        mean semi-major axis less 6378.137 km
    epoch              the start, t = 0
    inclination_deg    left out: Sun-synchronous
    raan_deg           ascending node at the epoch, from the mean equinox of date (0)
    ltan_h             in place of raan_deg: local mean solar time of the ascending node
    phase_deg          argument of latitude at the epoch, from the node (0). With an eccentricity,
                       perigee plus mean anomaly
    eccentricity (0)   arg_perigee_deg (0)
    model              "two_body", "j2" (first-order secular rates), "j4" (secular rates with J2,
                       J2 squared and J4) or "numerical" (integrated with J2, J3 and J4)
    sun_moon           numerical only: adds the pull of the Sun and the Moon (False)
    drag               numerical only: {density_kg_m3, height_km, scale_km, area_m2, mass_kg, cd}
    earth              "wgs84" (elevations over the ellipsoid) or "sphere" of 6378.137 km

Mean elements: the quick models leave out the short waves of J2, up to some kilometres that come and go
with each half orbit, and ``compare_models`` shows how much. UTC stands for UT1, the pole does not move,
light bends nowhere. In the shadow means that the centre of the Sun is behind the Earth.
"""

from struct import iter_unpack

from . import _core

__version__: str = _core.__version__
__all__ = ["compare_models", "cover", "day", "decay", "look", "orbit", "rocket", "track"]


def orbit(inputs=None, /, **named):
    """The numbers of an orbit.

    period_s (node to node), keplerian_period_s, revs_per_day, semi_major_axis_km, inclination_deg,
    raan_deg, ltan_h, speed_km_s, ground_speed_km_s (over a turning Earth, mean), raan_rate_deg_day,
    arg_perigee_rate_deg_day, u_rate_deg_s, track_shift_km (between two passes of the equator),
    beta_deg now, beta_min_deg and beta_max_deg over the year that follows, eclipse_min_s and
    eclipse_max_s per orbit over that year, eclipse_max_day (days after the epoch) and
    eclipse_max_date, sunlit_share over the year.
    "numerical" measures the rates on the integrated orbit, which must not lie on the equator.

    >>> round(orbit(altitude_km=700, epoch="2027-03-21T12:00:00Z", ltan_h=10.5)["inclination_deg"], 3)
    98.188
    """
    return _core.call("orbit", {**(inputs or {}), **named})


def track(inputs=None, /, **named):
    """Where the satellite is: the orbit, duration_s and step_s (60), and optional from_s (0).

    Lists of one length: t_s, eci_km and eci_km_s (true equator and mean equinox of date),
    ecef_km, lat_deg (geodetic with wgs84), lon_deg, alt_km, sunlit (0 or 1).
    """
    return _core.call("track", {**(inputs or {}), **named})


def compare_models(inputs=None, /, **named):
    """How far the quick models drift from the integrated orbit: the orbit without model, and days ([1, 7, 30]).

    All start from the same mean orbit. rows: one dict for each model and day with distance_km (the
    greatest over the orbit that ends then), along_km and along_s (its mean along the track, positive
    when the quick model is ahead), cross_km (greatest out of the plane), radial_km (greatest).
    sun_moon and drag add these pulls to the integrated orbit, as in ``track``. A mean orbit with an
    eccentricity above 0.05 is turned into a true one only to some kilometres.
    """
    return _core.call("compare_models", {**(inputs or {}), **named})


def cover(inputs=None, /, **named):
    """What a fleet of circular orbits sees of places on the ground.

    altitude_km, epoch, days, places [[lat, lon], ...], inclination_deg, model, earth: as above.
    planes, per_plane, phasing (0), spread "delta" (nodes over 360 degrees) or "star" (180), raan_deg
    and phase_deg of the first satellite. Or spread "explicit" with satellites [[raan, phase], ...].
    lost: numbers of satellites that are out, counted plane by plane from 0.
    A satellite sees a place above mask_deg (0) and, when given, with a look angle from the vertical
    between min_look_deg and max_look_deg, and while the Sun is above sun_min_deg at the place.
    side "both", "left" or "right" is for a radar that makes its picture from the way it flies: it takes a
    place only while that stands straight to the side, at the closest approach. A pass that comes nearer than
    min_look_deg then gives nothing, where a camera ("any") still sees the place before and after. Each
    pass is as long as least_s, the time of an image, around that moment.
    step_s (30, at most 60) only spaces the search: the edges of a pass are refined to a millisecond, and
    a pass shorter than the step is found by its highest point.

    satellites (in service), places: one dict each with lat, lon, longest_gap_s, longest_gap_at_s
    (its start), longest_gap_open, mean_gap_s, wait_p50_s, wait_p95_s, wait_p99_s and wait_mean_s of
    a request at a random moment of the period, in_view_share, mean_in_view, least_in_view (the fewest
    at any moment), passes_per_day.
    worst: for each of these the worst place, {value, place (its number), at_s for the gap}.

    A gap that is cut by the start or the end of the period is followed beyond it, up to the length
    of the period and at least one day, so its whole length counts. When even that finds no pass,
    longest_gap_open is true: the true value is at least the one given, and so are the waits.
    within=True ends such a gap with the period instead, for a season outside which nobody asks. Then
    longest_gap_open is true for a place without any pass. least_s leaves out the passes that are
    shorter, such as those in which an image does not fit.
    A pass that is under way at the start is in view, and is not counted as one that begins.

    With passes=True each place has its passes [[from_s, to_s, satellite], ...] as well, and with
    passes="packed" the same as bytes, three float64 a pass, for numpy.frombuffer: a twentieth of the room.
    With one place and gaps=True also gaps [[from_s, to_s], ...] and passes [[from_s, to_s, satellite], ...].
    """
    asked = {**(inputs or {}), **named}
    if asked.get("passes") == "packed":
        return _core.call("cover", asked | {"passes": True})
    found = _core.call("cover", asked)
    for place in found["places"] if asked.get("passes") else ():
        place["passes"] = [[begin, end, int(one)] for begin, end, one in iter_unpack("=3d", place["passes"])]
    return found


def day(inputs=None, /, **named):
    """One satellite in service: light, passes, images, power and data, stepped together.

    The orbit, and days, step_s (10), then any of:
    stations   [{name, lat, lon, alt_m (0), mask_deg (5), rate_mbps: a number or [[elevation, Mbit/s], ...],
               booked: [[from_s, to_s], ...] times when somebody else has the station}]
    targets    [{name, lat, lon}] with camera {max_look_deg, min_look_deg (0), side ("any", as in cover),
               sun_min_deg, seconds, gb}: one image at each pass, at the smallest free look angle, counted
               from the direction to the centre of the Earth
    imaging_share   in place of targets: the payload works this share of the time, and camera {seconds, gb}
               gives its data rate
    array      {power_w: full power facing the Sun at 1 AU, tracking: "sun" or "fixed", normal: [forward, left, up]}
    loads      {base_w, payload_w while imaging, radio_w while sending}
    battery    {wh, efficiency (of a charge and discharge together, 0.9), start (1)}
    recorder   {gb, start_gb (0)}

    One radio, one camera, first in first out. With two stations in view the radio stays with the one
    it has, then takes the one that is seen longest. No image is taken when the recorder has no room for it.

    An image takes its room when it begins and can go down when it ends. Its age counts from its middle.

    Two keys, and days and period_s.
    lanes, for a picture: sunlit [[from_s, to_s], ...], passes [{station, from_s, to_s, highest_deg,
    highest_s, gb}], images [{target, at_s, look_deg, delivered_s or None, station}], battery
    [[t_s, share], ...] and recorder [[t_s, gb], ...], thinned, every extreme kept.
    results: battery_min and battery_min_s (when), battery_empty_s (how long), orbit_energy_wh (mean of
    what an orbit adds to a battery without limits, negative when it drains), orbit_energy_min_wh and
    _min_s, energy {array, spilled, loads, losses, unserved, stored} in Wh, images_due, images_taken,
    images_delivered, images_waiting, images_no_room, images_busy (another one was being taken),
    images_short (the pass is shorter than the image), delivery_worst_s and delivery_worst_at_s (the
    image), delivery_worst_open (it still waits at the end: at least that long), delivery_p95_s (of those
    delivered), waiting_oldest_s, recorder_room_min_gb and _min_s, data {taken, delivered, left, refused}
    in GB, contact_min_per_day, gb_per_day, contact_unused_share, longest_silence_s and _at_s (within the
    period), eclipse_max_s and _at_s, sunlit_share, stations [{name, passes, contact_min_per_day,
    gb_per_day, unused_share}].
    A value that has no sense without its part (no battery, no station) is None.
    """
    return _core.call("day", {**(inputs or {}), **named})


def look(inputs=None, /, **named):
    """Whether an instrument sees the Sun, the Moon or the Earth.

    The orbit as in ``orbit``, whole days, step_s (60), and axis [forward, left, up]: where the instrument
    looks from a body that follows its orbit, up away from the Earth. sun_deg, moon_deg and earth_deg: the
    angle from that axis that the edge of each has to keep. The Sun and the Moon count in the time only
    when their angle is given.

    sun and moon: room_deg (the least room to the edge beyond that angle, negative inside), at_s (when) and
    hours inside. earth_deg: the same room for the Earth, which stands still. clear_share: the time without
    Sun and Moon. by_day the same for each day, worst_day the first of the lowest.
    The Sun disturbs nobody while the satellite is in the shadow. The least room does not know of that.
    """
    return _core.call("look", {**(inputs or {}), **named})


def decay(inputs=None, /, **named):
    """How long a circular orbit lasts, and what it costs to hold it.

    altitude_km, inclination_deg (90), epoch, mass_kg, area_m2, cd (2.2), until_km (120).
    density {days: [from the epoch] or dates: ["2027-01-01", ...], heights_km: [...],
    kg_m3: [[one row for each date], ...]}, read straight in time and logarithmic in height.
    thrust {newton, isp_s, propellant_kg, use: "hold" the height until the propellant is out, or
    "lower" it all the way, days: [from, to] when it may work}.

    mass_kg holds the propellant too. A table with one date holds for a hundred years.

    days (None when the table ends first), date, end_km, track [[day, km], ...], hold_m_s_year (to hold
    the start height, mean over the table), hold_worst_m_s_year, propellant_used_kg, held_days.
    """
    return _core.call("decay", {**(inputs or {}), **named})


def rocket(inputs=None, /, **named):
    """Small laws, one for each value of ``law``.

    "propellant"  isp_s, dry_kg or wet_kg, and delta_v_m_s or propellant_kg: gives the three others
    "hohmann"     from_km, to_km (heights), plane_change_deg (0): first_m_s, second_m_s, delta_v_m_s,
                  first_turn_deg (the best share of the turn at the first burn), hours
    "spiral"      the same with low thrust (Edelbaum): delta_v_m_s, and days with accel_m_s2, or days and
                  propellant_kg with thrust_n, isp_s and wet_kg
    "dispose"     altitude_km, perigee_km: delta_v_m_s to lower the perigee
    "link"        altitude_km and one of elevation_deg, look_deg or ground_km (radius of the footprint along
                  the ground): all three, with range_km, earth_angle_deg, footprint_km (ground_km again) and
                  off_axis_deg, against an antenna turned tilt_deg (0) from the vertical and around_deg (0)
                  away from the place
    """
    return _core.call("rocket", {**(inputs or {}), **named})
