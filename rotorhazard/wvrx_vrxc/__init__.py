"""RotorHazard VRx control for wifi-vrx: tunes each wvrx-server receiver to its seat's frequency."""

import json
import logging
import urllib.error
import urllib.request
from time import monotonic

from eventmanager import Evt
from RHUI import UIField, UIFieldType
from VRxControl import VRxController, VRxDevice, VRxDeviceMethod

logger = logging.getLogger(__name__)

URL_OPTION = "wvrx_url"
DEFAULT_URL = "http://localhost:8090"
TIMEOUT = 1.5


class WifiVrxController(VRxController):
    def __init__(self, rhapi):
        self._api = rhapi
        super().__init__("wvrx", "wifi-vrx")

    def _url(self):
        return (self._api.db.option(URL_OPTION, None) or DEFAULT_URL).rstrip("/")

    def _request(self, method, path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self._url() + path, data=data, method=method, headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=TIMEOUT) as res:
            return json.load(res)

    def _seat_frequencies(self):
        profile = self._api.race.frequencyset
        return json.loads(profile.frequencies)["f"] if profile else []

    def _tune(self, device, frequency):
        # 0 means the seat is off in RotorHazard; leave its receiver where it is.
        if not frequency:
            return
        device.last_request = monotonic()
        try:
            self._request("PUT", f"/api/receivers/{device.id}/channel", {"channel": str(frequency)})
            device.last_response = monotonic()
            logger.info(f"wifi-vrx: {device.id} (seat {device.map.seat + 1}) to {frequency} MHz")
        except urllib.error.HTTPError as e:
            device.last_response = monotonic()
            logger.warning(f"wifi-vrx: {device.id} to {frequency} MHz refused: {e.read().decode(errors='replace')}")
        except OSError as e:
            logger.warning(f"wifi-vrx: {device.id} to {frequency} MHz failed: {e}")

    def _devices_for_seat(self, seat):
        return [d for d in self.devices.values() if d.map.method == VRxDeviceMethod.ALL or d.map.seat == seat]

    def refresh(self):
        """Mirrors wvrx-server's receivers as devices; a new one is tuned to its seat at once."""
        try:
            receivers = self._request("GET", "/api/receivers")
        except OSError as e:
            for d in self.devices.values():
                d.connected = d.ready = False
            logger.debug(f"wifi-vrx: {self._url()} unreachable: {e}")
            return
        seen = set()
        for i, rx in enumerate(receivers):
            seen.add(rx["id"])
            device = self.devices.get(rx["id"])
            if device is None:
                device = VRxDevice()
                device.id = rx["id"]
                device.type = "wifi-vrx"
                device.map.method = VRxDeviceMethod.SEAT
                # rx1 takes seat 1 (node 0), and so on.
                device.map.seat = i
                self.addDevice(device)
                freqs = self._seat_frequencies()
                if i < len(freqs):
                    self._tune(device, freqs[i])
            device.name = f"{rx['id']} {rx.get('channel', '')}"
            device.address = rx.get("rtsp")
            device.connected = True
            device.ready = rx.get("state") == "running"
            device.video_lock = bool((rx.get("live") or {}).get("locked"))
            device.extended_properties = {"channel": rx.get("channel"), "mhz": rx.get("mhz"), "state": rx.get("state")}
        for gone in [d for d in self.devices.values() if d.id not in seen]:
            self.removeDevice(gone)

    def onStartup(self, _args):
        self.refresh()

    def onFrequencySet(self, args):
        for device in self._devices_for_seat(args["nodeIndex"]):
            self._tune(device, args["frequency"])

    def onOptionSet(self, args):
        if args.get("option") == URL_OPTION:
            self.devices.clear()
            self.refresh()

    def updateStatus(self):
        self.refresh()


def initialize(rhapi):
    rhapi.ui.register_panel("wvrx", "wifi-vrx", "settings")
    rhapi.fields.register_option(
        UIField(URL_OPTION, "wvrx-server address", UIFieldType.TEXT, value=DEFAULT_URL, desc="Where wvrx-server's web page and API are, e.g. http://localhost:8090"),
        "wvrx",
    )
    rhapi.events.on(Evt.VRX_INITIALIZE, lambda args: args["register_fn"](WifiVrxController(rhapi)), name="wvrx_vrxc")
