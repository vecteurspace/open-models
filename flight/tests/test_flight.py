"""What flight says against programs that share none of its code.

The tolerances below were fixed before the first comparison. One was widened after it: the mean power of the solar study,
by 0.02 %, for the distance of the Sun.
"""

import math
import random

import erfa
import numpy as np
import pytest
from numpy.polynomial import legendre
from scipy.integrate import solve_ivp

import vecteur_flight as flight

EPOCH = "2027-03-21T00:00:00Z"
JD = erfa.dtf2d("UTC", 2027, 3, 21, 0, 0, 0.0)
MU, RADIUS, SPIN, DAY = 398600.4418, 6378.137, 7.292115e-5, 86400.0
ZONAL = [0, 0, 1.08262668e-3, -2.5324105e-6, -1.6198976e-6]
PATH_M = 10.0  # integrated path after a day, against DOP853
SUN_DEG, GREENWICH_DEG = 0.02, 0.0005
EDGE_S = 0.5  # edge of a pass, against Vecteur Constellation
SGP4_S = 5.0  # the same against SGP4, which adds the short waves and the lift of J3 (some km)
SHARE = 5e-3  # drag and decay, against an older program of ours and a general integrator
CLOSED = 1e-9  # what goes in comes out, as a share


# Independent programs


def pull(r, bodies, drag):
    """Gradient of the potential, by a step along the imaginary axis."""
    a = np.empty(3)
    for k in range(3):
        c = r.astype(complex)
        c[k] += 1e-20j
        d = np.sqrt((c * c).sum())
        a[k] = (MU / d * (1 - sum(j * (RADIUS / d) ** n * legendre.legval(c[2] / d, [0] * n + [1]) for n, j in enumerate(ZONAL)))).imag / 1e-20
    for mu, body in bodies:
        a += mu * ((body - r) / np.linalg.norm(body - r) ** 3 - body / np.linalg.norm(body) ** 3)
    return a


def bodies(t):
    tt = JD[1] + (t + 69.184) / DAY
    turn = erfa.pmat06(JD[0], tt) * erfa.DAU / 1000
    return [(1.32712440018e11, -turn @ erfa.epv00(JD[0], tt)[0]["p"]), (4902.800066, turn @ erfa.moon98(JD[0], tt)["p"])]


@pytest.mark.parametrize("orbit, more", [
    (dict(altitude_km=700, ltan_h=10.5), {}),
    (dict(altitude_km=420, inclination_deg=51.6, phase_deg=77), {}),
    (dict(altitude_km=12000, inclination_deg=30, eccentricity=0.6, arg_perigee_deg=40), {}),
    (dict(altitude_km=350, inclination_deg=97), dict(drag=dict(density_kg_m3=1e-11, height_km=350, scale_km=50, area_m2=4, mass_kg=200))),
    (dict(altitude_km=35786, inclination_deg=1), dict(sun_moon=True)),
    (dict(altitude_km=700, inclination_deg=60), dict(sun_moon=True)),
])
def test_integrated_path_against_dop853(orbit, more):
    ours = flight.track(epoch=EPOCH, model="numerical", duration_s=DAY, step_s=3600, **orbit, **more)
    drag = more.get("drag")
    knots = [bodies(t) for t in np.arange(0, DAY + 1, 3600)] if more.get("sun_moon") else []

    def rate(t, y):
        k = min(int(t // 3600), 23)
        near = [(a[0], a[1] * (k + 1 - t / 3600) + b[1] * (t / 3600 - k)) for a, b in zip(knots[k], knots[k + 1])] if knots else []
        a = pull(y[:3], near, drag)
        if drag:
            wind = y[3:] - np.cross([0, 0, SPIN], y[:3])
            density = drag["density_kg_m3"] * math.exp(-(np.linalg.norm(y[:3]) - RADIUS - drag["height_km"]) / drag["scale_km"])
            a = a - 500 * density * 2.2 * drag["area_m2"] / drag["mass_kg"] * np.linalg.norm(wind) * wind
        return np.r_[y[3:], a]

    start = np.r_[ours["eci_km"][0], ours["eci_km_s"][0]]
    theirs = solve_ivp(rate, (0, DAY), start, method="DOP853", rtol=1e-12, atol=1e-11, t_eval=ours["t_s"])
    far = 1000 * np.linalg.norm(theirs.y[:3].T - np.array(ours["eci_km"]), axis=1).max()
    print(orbit, sorted(more), f"{far:.5f} m")
    assert far < PATH_M


def test_sun_and_greenwich_against_erfa():
    worst = [0, 0]
    for year in range(2020, 2050, 3):
        for month in range(1, 13):
            jd = erfa.dtf2d("UTC", year, month, 11, 7, 30, 0.0)
            text = f"{year}-{month:02d}-11T07:30:00Z"
            tt = jd[1] + 69.184 / DAY  # beta, the angle from a plane to the Sun, tells where the Sun is
            sun = -erfa.pmat06(jd[0], tt) @ erfa.epv00(jd[0], tt)[0]["p"]
            for i, node in ((90, 0), (90, 90), (0, 0)):
                normal = [math.sin(math.radians(node)) * (i > 0), -math.cos(math.radians(node)) * (i > 0), float(i == 0)]
                theirs = math.degrees(math.asin(sun @ normal / np.linalg.norm(sun)))
                ours = flight.orbit(altitude_km=20000, inclination_deg=i, raan_deg=node, epoch=text, model="two_body")["beta_deg"]
                # Near its greatest the angle hides an error: count the others.
                if abs(theirs) < 80:
                    worst[0] = max(worst[0], abs(ours - theirs))
            hour = flight.orbit(altitude_km=20000, inclination_deg=5, raan_deg=0, epoch=text)["ltan_h"]
            worst[1] = max(worst[1], abs(((7.5 - hour) * 15 - math.degrees(erfa.gmst82(*jd)) + 180) % 360 - 180))
    print(f"Sun {worst[0]:.4f} deg, Greenwich {worst[1]:.6f} deg")
    assert worst[0] < SUN_DEG and worst[1] < GREENWICH_DEG


def test_a_day_against_a_plain_loop():
    """One second at a time, with places and Sun from ERFA and an orbit written out again."""
    case = dict(altitude_km=600, inclination_deg=97.8, raan_deg=30, phase_deg=10, epoch=EPOCH, days=2)
    station = dict(name="N", lat=69.0, lon=19.0, alt_m=100, mask_deg=7, rate_mbps=[[7, 60], [40, 240]], booked=[[20000, 26000]])
    targets = [dict(name=str(k), lat=-40 + 8 * k, lon=25 * k - 170) for k in range(12)]
    ours = flight.day(**case, step_s=5, stations=[station], targets=targets, camera=dict(max_look_deg=35, sun_min_deg=5, seconds=12, gb=6),
                      array=dict(power_w=400, tracking="fixed", normal=[0, -0.5, 1]), loads=dict(base_w=45, payload_w=200, radio_w=90),
                      battery=dict(wh=300, efficiency=0.88, start=0.9), recorder=dict(gb=30))
    r, t = ours["results"], np.arange(0, 2 * DAY) + 0.5
    a = RADIUS + 600
    n, i = math.sqrt(MU / a**3), math.radians(97.8)
    k = 1.5 * ZONAL[2] * (RADIUS / a) ** 2 * n
    u = math.radians(10) + (n + k * (4 * math.cos(i) ** 2 - 1)) * t
    node = math.radians(30) - k * math.cos(i) * t
    green = erfa.gmst82(*JD) + SPIN * t

    def place(w):
        return np.c_[np.cos(w) * np.cos(u) - np.sin(w) * np.sin(u) * math.cos(i), np.sin(w) * np.cos(u) + np.cos(w) * np.sin(u) * math.cos(i), np.sin(u) * math.sin(i)]

    up, fixed = place(node), place(node - green) * a
    left = np.c_[np.sin(node) * math.sin(i), -np.cos(node) * math.sin(i), np.full_like(t, math.cos(i))]
    tt = JD[1] + (t + 69.184) / DAY
    sun = np.einsum("tij,tj->ti", -erfa.pmat06(JD[0], tt), erfa.epv00(JD[0], tt)[0]["p"])
    far = np.linalg.norm(sun, axis=1)
    sun /= far[:, None]
    stretch = np.array([1, 1, 1 / (1 - 1 / 298.257223563)])
    s, p = sun * stretch, up * a * stretch
    s /= np.linalg.norm(s, axis=1)[:, None]
    along = (s * p).sum(1)
    lit = (along > 0) | (np.linalg.norm(p - along[:, None] * s, axis=1) > RADIUS)
    facing = np.clip(((-0.5 * left + up) * sun).sum(1) / math.sqrt(1.25), 0, None) * lit / far**2

    def seen(lat, lon, height):
        lat, lon = math.radians(lat), math.radians(lon)
        ray = fixed - erfa.gd2gc(erfa.WGS84, lon, lat, height) / 1000
        ray /= np.linalg.norm(ray, axis=1)[:, None]
        zenith = np.array([math.cos(lat) * math.cos(lon), math.cos(lat) * math.sin(lon), math.sin(lat)])
        high = np.degrees(np.arcsin(ray @ zenith))
        look = np.degrees(np.arccos((ray * fixed).sum(1) / a))
        daylight = np.c_[np.cos(green) * sun[:, 0] + np.sin(green) * sun[:, 1], np.cos(green) * sun[:, 1] - np.sin(green) * sun[:, 0], sun[:, 2]] @ zenith
        return high, look, np.degrees(np.arcsin(daylight))

    high = seen(69, 19, 100)[0]
    contact = (high > 7) & ~((t > 20000) & (t < 26000))
    speed = np.interp(high, [7, 40], [60, 240]) / 8000
    images = []
    for target in targets:
        above, look, daylight = seen(target["lat"], target["lon"], 0)
        good = (above > 0) & (look < 35) & (daylight > 5)
        edges = np.flatnonzero(np.diff(np.r_[False, good, False]))
        for x, y in edges.reshape(-1, 2):
            best = x + int(np.argmin(look[x:y]))
            if y - x > 12:
                images.append((min(max(best - 6, x), y - 12), target["name"]))
    level, least, queue, delivered, busy = 270.0, (1, 0), [], {}, set()
    for begin, _ in images:
        busy.update(range(begin, begin + 12))
    for second in range(len(t)):
        queue += [[name, begin, 6.0] for begin, name in images if begin == second]
        send = contact[second] and queue and queue[0][1] + 12 <= second
        if send:
            queue[0][2] -= speed[second]
            if queue[0][2] <= 0:
                delivered[queue.pop(0)[1]] = second
        net = 400 * facing[second] - 45 - 200 * (second in busy) - 90 * bool(send)
        level = min(300, level + net / 3600 * (0.88 if net > 0 else 1))
        least = min(least, (level / 300, second))
    assert r["battery_min"] == pytest.approx(least[0], abs=1e-3) and abs(r["battery_min_s"] - least[1]) < 10
    assert r["contact_min_per_day"] == pytest.approx(contact.sum() / 120, abs=0.05)
    assert r["sunlit_share"] == pytest.approx(lit.mean(), abs=1e-4)
    assert r["images_taken"] == len(images) > 5 and r["images_delivered"] == len(delivered) > 3
    mine = [image["delivered_s"] for image in ours["lanes"]["images"] if image["delivered_s"]]
    assert np.abs(np.array(mine) - np.array(sorted(delivered.values()))).max() < 3


# Vecteur Constellation, the package beside this one


def walker(total, planes, phasing, height, tilt, spread="delta", node=0.0, phase=0.0):
    return dict(pattern=spread, satellites=total, planes=planes, phasing=phasing, altitude_km=float(height), inclination_deg=float(tilt),
                raan0_deg=node, arg_lat0_deg=phase, perturbation="j2_secular")


def released(fleet, sites, mask, hours, **more):
    engine = pytest.importorskip("vecteur_constellation")
    case = engine.example("coverage_screen")
    places = [dict(id=f"s{k}", lat_deg=lat, lon_deg=lon) for k, (lat, lon) in enumerate(sites)]
    case["inputs"].update(constellations=[dict(name="W", walker=fleet)], sites=places, elevation_mask_deg=float(mask), horizon_h=hours, random_check=None, **more)
    return engine.simulate(case)["constellations"][0]


def windows(fleet, sites, mask, hours):
    out = released(fleet, sites, mask, hours, list_windows=True)
    assert not out["windows_truncated"] and not out["unresolved_touches"]
    return [sorted([w["start_s"], min(w["end_s"], hours * 3600)] for w in site["windows"] if w["start_s"] < hours * 3600) for site in out["sites"]]


def greenwich():
    """Constellation starts with Greenwich on its first axis."""
    return math.degrees(erfa.gmst82(*JD))


SITES = [[0, 0], [5, 40], [25, -100], [45, 3], [60, 170], [-33, -70], [78.2, 15.4]]


@pytest.mark.parametrize("total, planes, phasing, height, tilt, spread", [
    (1, 1, 0, 550, 97.6, "delta"), (12, 3, 1, 550, 53, "delta"), (24, 4, 2, 1200, 87.9, "star"), (6, 2, 1, 1900, 55, "delta")])
@pytest.mark.parametrize("mask", [0.0, 5.0, 25.0])
def test_passes_against_constellation(total, planes, phasing, height, tilt, spread, mask):
    fleet = walker(total, planes, phasing, height, tilt, spread, 10.0, 20.0)
    ours = dict(altitude_km=height, inclination_deg=tilt, epoch=EPOCH, planes=planes, per_plane=total // planes, phasing=phasing,
                spread=spread, raan_deg=(greenwich() + 10) % 360, phase_deg=20, days=3, mask_deg=mask, gaps=True, earth="sphere")
    worst, count = 0, 0
    for site, theirs in zip(SITES, windows(fleet, SITES, mask, 72.0), strict=True):
        out = flight.cover(**ours, places=[site])
        mine = sorted(p[:2] for p in out["passes"])
        assert len(mine) == len(theirs)
        if mine:
            worst, count = max(worst, np.abs(np.array(mine) - np.array(theirs)).max()), count + len(mine)
    print(count, "passes, worst edge", worst, "s")
    assert worst < EDGE_S


@pytest.mark.parametrize("total, planes, phasing, height, tilt, mask", [(40, 10, 5, 550, 55, 10), (12, 3, 1, 550, 53, 5), (4, 2, 1, 600, 97.8, 5)])
def test_gaps_and_waits_against_constellation(total, planes, phasing, height, tilt, mask):
    rows = released(walker(total, planes, phasing, height, tilt), SITES, mask, 72.0)["sites"]
    ours = dict(altitude_km=height, inclination_deg=tilt, epoch=EPOCH, planes=planes, per_plane=total // planes, phasing=phasing,
                raan_deg=greenwich(), days=3, mask_deg=mask, places=SITES)
    changed, compared = 0, 0
    for theirs, row, flat in zip(rows, flight.cover(**ours, earth="sphere")["places"], flight.cover(**ours)["places"], strict=True):
        if theirs["censored"]:
            continue
        assert row["longest_gap_s"] == pytest.approx(60 * theirs["max_gap_min"], abs=EDGE_S)
        assert row["wait_p95_s"] == pytest.approx(60 * theirs["wait_quantile_exact_min"], abs=EDGE_S)
        assert row["in_view_share"] == pytest.approx(theirs["coverage_fraction"], abs=1e-5)
        assert row["mean_in_view"] == pytest.approx(theirs["mean_in_view"], abs=1e-5)
        changed, compared = max(changed, abs(flat["longest_gap_s"] - row["longest_gap_s"])), compared + 1
    print(compared, "places; the flattening of the Earth moves the longest gap by up to", changed, "s")
    assert compared >= 5


def test_passes_against_sgp4():
    engine = pytest.importorskip("vecteur_constellation")
    height, tilt, node, phase = 600, 97.8, 40.0, 10.0
    # SGP4 takes the mean motion of Kozai and turns it into that of Brouwer, which is ours.
    ours = math.sqrt(MU / (RADIUS + height) ** 3)
    kozai = ours
    for _ in range(20):
        a = (398600.8 / kozai**2) ** (1 / 3) / 6378.135
        d = 0.75 * 1.082616e-3 * (3 * math.cos(math.radians(tilt)) ** 2 - 1)
        first = d / a**2
        a *= 1 - first * (1 / 3 + first * (1 + 134 / 81 * first))
        kozai = ours * (1 + d / a**2)

    def signed(line):
        return line + str(sum(int(c) if c.isdigit() else c == "-" for c in line) % 10)

    lines = [signed("1 90001U 26001A   27080.00000000  .00000000  00000-0  00000-0 0  999"),
             signed(f"2 90001 {tilt:8.4f} {node:8.4f} 0000001   0.0000 {phase:8.4f} {kozai * DAY / math.tau:11.8f}    1")]
    case = engine.example("fleet_access")
    case["inputs"].update(start_utc=EPOCH, horizon_h=24, mask_deg=10, failures=[], list_windows=True, sites=[dict(id="A", lat_deg=69.0, lon_deg=19.0)],
                          satellites=[dict(plane="p", theory="SGP4", line1=lines[0], line2=lines[1])])
    theirs = np.array([[w["start_s"], w["end_s"]] for w in engine.simulate(case)["windows"]])
    out = flight.cover(altitude_km=height, inclination_deg=tilt, raan_deg=node, phase_deg=phase, epoch=EPOCH, planes=1, per_plane=1, days=1,
                       mask_deg=10, places=[[69, 19]], gaps=True, earth="sphere", model="j4")
    worst = np.abs(np.array([p[:2] for p in out["passes"]]) - theirs).max()
    print(len(theirs), "passes, worst edge", worst, "s")
    assert len(theirs) > 5 and worst < SGP4_S


# Programs of ours that came before this one and share none of its code, asked once on 26 December 2026. They are not public: their numbers stand here.

# Share in the shadow in %, mean power of 100 W in W, each with what the samples of 15 s can be off by, and the longest eclipse in minutes.
@pytest.mark.parametrize("height, hours, shadow, off, power, unsure, longest", [
    (500, 12, 37.76957937, 0.001333856851, 62.24621574, 0.001334334381, 36.0), (700, 18, 3.552990752, 0.001464514673, 96.57322242, 0.00142419815, 19.0),
    (600, 9.5, 33.32511803, 0.001673308424, 66.67787519, 0.001672286538, 33.75)])
def test_light_against_the_solar_study(height, hours, shadow, off, power, unsure, longest):
    r = flight.day(altitude_km=height, ltan_h=hours, epoch="2025-01-01", earth="sphere", days=366, step_s=60, array=dict(power_w=100))["results"]
    # The Almanac gives the distance of the Sun to 0.0001 of itself.
    assert 100 - 100 * r["sunlit_share"] == pytest.approx(shadow, abs=1.1 * off)
    assert r["energy"]["array"] / 366 / 24 == pytest.approx(power, abs=1.1 * unsure + 2e-4 * power)
    assert abs(r["eclipse_max_s"] - 60 * longest) < 16


def test_acquisitions_and_first_contacts_against_constellation():
    one = walker(1, 1, 0, 600, 97.8)
    seen, station = windows(one, [[40, 0]], 50, 241.0)[0], windows(one, [[60, 20]], 5, 264.0)[0]
    middles = [(a + b) / 2 for a, b in seen if a + b < 480 * 3600]
    theirs = [(t, next(max(a, t) for a, b in station if b > t)) for t in middles]
    look = math.degrees(math.asin(RADIUS / (RADIUS + 600) * math.cos(math.radians(50))))
    out = flight.day(altitude_km=600, inclination_deg=97.8, raan_deg=greenwich(), epoch=EPOCH, days=11, earth="sphere", targets=[dict(name="T", lat=40, lon=0)],
                     camera=dict(max_look_deg=look, seconds=0.001, gb=0), stations=[dict(name="N", lat=60, lon=20, mask_deg=5, rate_mbps=1)])
    mine = [i["at_s"] for i in out["lanes"]["images"] if i["at_s"] < 240 * 3600]
    assert len(mine) == len(theirs) > 5
    first = [min(max(p["from_s"], t) for p in out["lanes"]["passes"] if p["to_s"] > t) for t in mine]
    apart = [np.abs(np.array(a) - [e[k] for e in theirs]).max() for k, a in enumerate((mine, first))]
    print(len(mine), "acquisitions,", apart, "s apart at most")
    # Theirs is the middle of the pass, ours the closest point: the turning Earth sets them a little apart.
    assert max(apart) < 2


# Speed in m/s, coast in minutes, and propellant in kg of ten tonnes at 320 s.
@pytest.mark.parametrize("low, high, a, b, speed, coast, used", [
    (400, 700, 51.6, 51.6, 164.2524312, 47.82494013, 509.9470039), (300, 35786, 28.5, 0, 4231.307119, 316.5035273, 7403.326518),
    (1200, 500, 87.9, 80, 1079.845445, 50.96467952, 2911.454852), (700, 650, 98.2, 98.3, 29.70146609, 49.12507359, 94.20058911)])
def test_two_burns_against_the_impulse_study(low, high, a, b, speed, coast, used):
    r = flight.rocket(law="hohmann", from_km=low, to_km=high, plane_change_deg=abs(a - b))
    # The study takes the share in steps of 0.1 %, ours is the best one.
    assert -1e-6 < speed - r["delta_v_m_s"] < 0.02
    assert r["hours"] * 60 == pytest.approx(coast, rel=1e-9)
    assert flight.rocket(law="propellant", isp_s=320, wet_kg=10000, delta_v_m_s=speed)["propellant_kg"] == pytest.approx(used, rel=1e-9)


# A mean density at 400 km in kg/m3, and the speed that 1,096 days take from 10 kg with 0.0366 m2.
@pytest.mark.parametrize("rho, lost", [(6.191964048e-13, 14.11795035), (2.436612469e-12, 55.55547932), (3.935320075e-12, 89.72658337)])
def test_holding_against_the_stationkeeping_study(rho, lost):
    r = flight.decay(altitude_km=400, inclination_deg=97.03003821, epoch=EPOCH, mass_kg=10, area_m2=0.0366, cd=2.2, density=dict(days=[0, 100], heights_km=[300, 500], kg_m3=[[rho, rho]] * 2))
    # Ours takes the wind along the track, the study also the wind across it: 0.1 %.
    assert r["hold_m_s_year"] == pytest.approx(lost / 1096 * 365.25, rel=SHARE)


def test_decay_against_a_written_out_integration():
    """An air that thins with the height and breathes with the seasons, on a table, and the fall through it by a general integrator."""
    air = lambda t, h: 2e-12 * math.exp(-(h - 440) / 60) * (1 + 0.6 * math.sin(2 * math.pi * t / 200))
    heights, days, tilt = list(range(380, 501, 5)), list(range(0, 2000, 3)), 97.4
    table = dict(days=days, heights_km=heights, kg_m3=[[air(t, h) for h in heights] for t in days])

    def fall(t, y):
        a = y[0]
        v = math.sqrt(MU / a)
        wind = SPIN * a * math.cos(math.radians(tilt))
        return [-2.2 * 1 / 100 * air(t, a - RADIUS) * 1e3 * math.sqrt(MU * a) * (1 - wind / v) ** 2 * DAY]
    for until in (450, 400):
        reached = lambda t, y: y[0] - RADIUS - until
        setattr(reached, "terminal", True)  # How solve_ivp is told to stop there.
        theirs = solve_ivp(fall, [0, 1999], [RADIUS + 500], events=reached, rtol=1e-9, max_step=1).t_events[0][0]
        ours = flight.decay(altitude_km=500, inclination_deg=tilt, epoch="2027-01-01", mass_kg=100, area_m2=1, density=table, until_km=until)["days"]
        print(until, "km after", ours, "and", theirs, "days")
        assert ours == pytest.approx(theirs, rel=SHARE)


# Published values, and formulas written out again


def test_published_cases():
    # Vallado, Fundamentals of Astrodynamics, examples 6-1 and 3-5. Kechichian, Journal of Guidance 20 (1997), for the spiral of Edelbaum.
    r = flight.rocket(law="hohmann", from_km=191.34411, to_km=35781.34857)
    assert r["delta_v_m_s"] == pytest.approx(3935.224, abs=0.01) and r["hours"] == pytest.approx(5.256713, abs=1e-5)
    hour = flight.orbit(altitude_km=700, inclination_deg=50, raan_deg=0, epoch="1992-08-20T12:14:00Z")["ltan_h"]
    assert (12 + 14 / 60 - hour) * 15 % 360 == pytest.approx(152.578788, abs=1e-5)
    r = flight.rocket(law="spiral", from_km=7000 - RADIUS, to_km=42166 - RADIUS, plane_change_deg=28.5, accel_m_s2=3.5e-4)
    assert r["delta_v_m_s"] == pytest.approx(5783.78, abs=0.1) and r["days"] == pytest.approx(191.263, abs=0.01)


def test_light_of_the_station_and_of_a_sun_synchronous_orbit():
    r = flight.orbit(altitude_km=700, ltan_h=10.5, epoch=EPOCH)
    assert r["inclination_deg"] == pytest.approx(98.19, abs=0.01) and r["raan_rate_deg_day"] == pytest.approx(360 / 365.2422, abs=1e-6)
    r = flight.orbit(altitude_km=420, inclination_deg=51.64, epoch=EPOCH, earth="sphere")
    a = RADIUS + 420
    # With the Sun in the plane of the orbit, which turns under it while the satellite crosses the shadow.
    longest = 2 * math.degrees(math.asin(RADIUS / a)) / (r["u_rate_deg_s"] + (r["raan_rate_deg_day"] * math.cos(math.radians(51.64)) - 360 / 365.2422) / DAY)
    assert r["eclipse_max_s"] == pytest.approx(longest, abs=1) and 35 < longest / 60 < 37
    assert r["eclipse_min_s"] == 0 and r["beta_max_deg"] == pytest.approx(51.64 + 23.44, abs=1)


def test_model_j4_follows_the_integrated_orbit():
    for orbit in (dict(altitude_km=700, ltan_h=10.5), dict(altitude_km=420, inclination_deg=51.6), dict(altitude_km=1200, inclination_deg=87.9)):
        rows = {(r["model"], r["day"]): r for r in flight.compare_models(epoch=EPOCH, **orbit)["rows"]}
        assert abs(rows["j4", 30]["along_km"]) < 0.5 < 10 < abs(rows["j2", 30]["along_km"]) < 60


# Laws that hold for any input


def random_day(seed):
    pick = random.Random(seed)
    u = pick.uniform
    case = dict(altitude_km=u(400, 1200), inclination_deg=u(40, 120), raan_deg=u(0, 360), epoch=EPOCH, days=u(0.3, 4), step_s=u(5, 60),
                stations=[dict(name=str(k), lat=u(-80, 80), lon=u(-180, 180), rate_mbps=u(5, 400), mask_deg=u(0, 15)) for k in range(pick.randint(0, 5))],
                array=dict(power_w=u(50, 500), tracking="fixed", normal=[u(-1, 1), u(-1, 1), 1]), loads=dict(base_w=u(20, 200), payload_w=u(0, 300), radio_w=u(0, 100)),
                battery=dict(wh=u(5, 400), efficiency=u(0.6, 1), start=u(0, 1)), recorder=dict(gb=u(5, 50), start_gb=u(0, 5)))
    if pick.random() < 0.5:
        case |= dict(imaging_share=u(0, 1), camera=dict(seconds=1, gb=u(0, 0.05)))
    else:
        case |= dict(targets=[dict(name=str(k), lat=u(-60, 60), lon=u(-180, 180)) for k in range(10)], camera=dict(max_look_deg=u(20, 50), seconds=u(1, 40), gb=u(0.1, 8)))
    return case


@pytest.mark.parametrize("seed", range(40))
def test_energy_and_data_go_somewhere(seed):
    case = random_day(seed)
    out = flight.day(**case)
    r, e, d = out["results"], out["results"]["energy"], out["results"]["data"]
    assert abs(e["array"] + e["unserved"] - e["loads"] - e["losses"] - e["spilled"] - e["stored"]) < CLOSED * (e["array"] + e["loads"])
    assert abs(d["taken"] - d["delivered"] - d["left"]) < CLOSED * max(1, d["taken"])
    assert min([*e.values()][:3]) >= 0 and e["losses"] >= 0 and e["unserved"] >= 0 and d["left"] <= case["recorder"]["gb"] + 1e-6
    shares = [p[1] for p in out["lanes"]["battery"]]
    assert min(shares) == pytest.approx(r["battery_min"], abs=1e-12) and 0 <= min(shares) and max(shares) <= 1
    assert shares[-1] - shares[0] == pytest.approx(e["stored"] / case["battery"]["wh"], abs=1e-9)
    # In the dark nothing charges: the level never rises between two edges of the light.
    dark = np.array(out["lanes"]["sunlit"]).ravel()
    for (t0, a), (t1, b) in zip(out["lanes"]["battery"], out["lanes"]["battery"][1:]):
        k = np.searchsorted(dark, [t0 + 1e-6, t1 - 1e-6])
        assert k[0] != k[1] or k[0] % 2 or b <= a + 1e-12


@pytest.mark.parametrize("seed", range(12))
def test_a_fleet_obeys_its_laws(seed):
    u = random.Random(seed).uniform
    case = dict(altitude_km=u(400, 1500), inclination_deg=u(30, 98), epoch=EPOCH, days=2, mask_deg=u(0, 30), planes=3, per_plane=3, phasing=1)
    places = [[u(-70, 70), u(-180, 180)] for _ in range(8)]
    whole = flight.cover(**case, places=places)["places"]
    fewer = flight.cover(**case, places=places, lost=[4])["places"]
    for a, b in zip(whole, fewer):
        assert a["longest_gap_s"] <= b["longest_gap_s"] + 0.01 and a["wait_p95_s"] <= b["wait_p95_s"] + 0.01 and a["in_view_share"] >= b["in_view_share"] - 1e-6
    # The same by a turn of everything about the pole.
    turned = flight.cover(**case, places=[[lat, lon + 77] for lat, lon in places], raan_deg=77)["places"]
    for a, b in zip(whole, turned):
        for key in ("longest_gap_s", "mean_gap_s", "wait_p99_s", "wait_mean_s"):
            assert a[key] == pytest.approx(b[key], abs=0.01)


def test_the_step_misses_no_pass():
    pick, count, shortest = random.Random(5), 0, 1e9
    for k in range(150):
        case = dict(altitude_km=pick.uniform(300, 2000), inclination_deg=pick.uniform(20, 150), epoch=EPOCH, planes=1, per_plane=1, days=20,
                    places=[[pick.uniform(-60, 60), pick.uniform(-180, 180)]], gaps=True)
        if k % 5 == 0:
            case |= dict(altitude_km=8500, eccentricity=pick.uniform(0, 0.5))
        look = pick.choice([1, 5, 20, 40])
        case |= [dict(mask_deg=pick.choice([0, 20, 60, 85])), dict(max_look_deg=look), dict(max_look_deg=look, min_look_deg=0.8 * look)][k % 3]
        fine, wide = (np.array([p[:2] for p in flight.cover(**case, step_s=step)["passes"]]).reshape(-1, 2) for step in (2, 60))
        assert fine.shape == wide.shape and np.abs(fine - wide).max(initial=0) < 0.01
        count, shortest = count + len(fine), min(shortest, (fine[:, 1] - fine[:, 0]).min(initial=1e9))
    print(count, "passes, the shortest", shortest, "s")


def test_thrust_spends_what_the_rocket_law_says():
    table = lambda rho: dict(days=[0], heights_km=[200, 800], kg_m3=[[rho, rho]])
    case = dict(altitude_km=600, epoch=EPOCH, mass_kg=100)
    # With no air to speak of, the speed gained on the way down is the push of the engine.
    r = flight.decay(**case, area_m2=0.001, density=table(1e-25), until_km=300, thrust=dict(newton=0.01, isp_s=1500, propellant_kg=5, use="lower"))
    push = flight.rocket(law="propellant", isp_s=1500, wet_kg=100, propellant_kg=r["propellant_used_kg"])["delta_v_m_s"]
    assert push == pytest.approx(flight.rocket(law="spiral", from_km=600, to_km=300)["delta_v_m_s"], rel=1e-4) and 0 < r["propellant_used_kg"] < 5
    # Held against a steady drag, the engine gives that drag as long as the propellant lasts.
    r = flight.decay(**case, area_m2=2, density=table(1e-12), thrust=dict(newton=0.01, isp_s=1500, propellant_kg=1))
    assert r["hold_m_s_year"] * 100 * r["held_days"] / 365.25 == pytest.approx(1 * 1500 * 9.80665, rel=1e-6) and r["days"] > r["held_days"]


def test_the_passes_of_many_places_and_the_fewest_at_once():
    asks = dict(altitude_km=1200, inclination_deg=87.9, epoch=EPOCH, planes=6, per_plane=12, spread="star", days=0.5, mask_deg=10)
    spots = [[0, 0], [50, 10], [-80, 100]]
    rows = flight.cover(**asks, places=spots, passes=True)["places"]
    for spot, row in zip(spots, rows):
        alone = flight.cover(**asks, places=[spot], gaps=True)
        assert row["passes"] == alone["passes"] and "passes" not in alone["places"][0]
        t = np.arange(0.5, DAY / 2, 1.0)
        seen = sum(((t >= a) & (t < b)).astype(int) for a, b, _ in row["passes"])
        assert seen.min() == row["least_in_view"]
        assert seen.mean() == pytest.approx(row["mean_in_view"], abs=1e-3)
    assert {r["least_in_view"] for r in rows} != {0}


def test_what_shines_into_an_instrument():
    """Half of the sky, seen from an orbit over the equator."""
    case = dict(altitude_km=700, inclination_deg=0, epoch="2027-03-21", days=2, earth="sphere", sun_deg=90)
    # Over a year the Sun, or its edge, stands above the level for half of each lap and a little more.
    year = flight.look(case | dict(days=365), axis=[0, 0, 1])
    assert year["clear_share"] == pytest.approx(0.5 - 0.27 / 180, abs=2e-4)
    assert year["sun"]["hours"] == pytest.approx(8760 * (1 - year["clear_share"]), abs=1e-6)
    # From straight down it is seen under the level only, until the Earth hides it.
    down, dip = flight.look(case, axis=[0, 0, -1]), math.degrees(math.acos(6378.137 / 7078.137))
    assert 1 - down["clear_share"] == pytest.approx((dip + 0.27) / 180, abs=2e-3)
    assert down["earth_deg"] == pytest.approx(dip - 90, abs=1e-9)
    # Its length says nothing. No direction is refused.
    assert flight.look(case, axis=[0, 0, -7]) == down
    with pytest.raises(ValueError, match="axis must not be zero"):
        flight.look(case, axis=[0, 0, 0])


def test_waits_are_those_of_random_requests():
    out = flight.cover(altitude_km=550, inclination_deg=53, epoch=EPOCH, planes=3, per_plane=2, days=2, mask_deg=10, places=[[40, 10]], gaps=True)
    asked = np.random.default_rng(1).uniform(0, 2 * DAY, 400_000)
    waits = np.zeros_like(asked)
    for a, b in out["gaps"]:
        inside = (asked > a) & (asked < b)
        waits[inside] = b - asked[inside]
    row = out["places"][0]
    assert waits.mean() == pytest.approx(row["wait_mean_s"], rel=0.01)
    for share in (50, 95, 99):
        assert np.percentile(waits, share) == pytest.approx(row[f"wait_p{share}_s"], abs=30)


def test_a_wrong_input_is_named():
    for call, words in (
        (lambda: flight.orbit(altitude_km=700), "epoch is missing"),
        (lambda: flight.orbit(altitude_km=700, epoch=EPOCH, modle="j2"), "modle is not an input"),
        (lambda: flight.orbit(altitude_km=9000, epoch=EPOCH), "Sun-synchronous"),
        (lambda: flight.day(altitude_km=500, epoch=EPOCH, days=1, stations=[dict(name="a", lat=95, lon=0, rate_mbps=1)]), r"stations\[0\]\.lat must lie"),
        (lambda: flight.cover(altitude_km=float("nan")), "altitude_km must be a finite"),
    ):
        with pytest.raises(ValueError, match=words):
            call()


def test_a_gap_can_end_with_the_season():
    """One place, once a day in reach for some days: the gap at the end counts to the last day, and a pass that is too short for an image is none."""
    asked = dict(altitude_km=560, inclination_deg=97.6, planes=1, per_plane=1, epoch="2028-03-20T00:00:00Z", days=10, max_look_deg=40, places=[[52, 4]], gaps=True)
    free, within = flight.cover(**asked), flight.cover(**asked, within=True)
    assert free["passes"] == within["passes"] and len(within["passes"]) > 1
    assert within["gaps"][0][0] == 0 and within["gaps"][-1][1] == 10 * 86400 and free["gaps"][-1][1] > 10 * 86400
    lengths = sorted(b - a for a, b, _ in within["passes"])
    fewer = flight.cover(**asked, within=True, least_s=lengths[0] + .01)
    assert len(fewer["passes"]) == len(lengths) - 1
    none = flight.cover(**asked, within=True, least_s=3600)["places"][0]
    assert none["longest_gap_open"] and none["longest_gap_s"] >= 10 * 86400
    with pytest.raises(ValueError, match="within"):
        flight.cover(**asked, least_s=5)
