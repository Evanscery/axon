"""Soniox, connecting in the background, and ending a turn it leaves open.

From hotaru-call (server/stt.py), without its eager end of turn: measured there, Soniox
commits 0.2-0.4 s after the local VAD anyway, and the guesses cost chat requests.
"""

import asyncio
import time
from collections.abc import AsyncGenerator

from loguru import logger
from pipecat.frames.frames import (
    Frame,
    InterimTranscriptionFrame,
    TranscriptionFrame,
    VADUserStartedSpeakingFrame,
    VADUserStoppedSpeakingFrame,
)
from pipecat.processors.frame_processor import FrameDirection, FrameProcessorSetup
from pipecat.services.soniox.stt import FINALIZE_MESSAGE, SonioxSTTService
from websockets.protocol import State

EARLY_SECONDS = 3  # of the caller's sound kept while Soniox connects
# Seconds of silence (the VAD's, and no new words) after which a turn Soniox has not ended is
# finalized: it should end within max_endpoint_delay_ms (1 s) of the speech, and usually does
# 0.2-0.6 s after the VAD. In real calls 4 turns in 25 ended 1.3-4.1 s after the VAD's "stopped",
# but a test call showed one way that happens with Soniox in time: the VAD stops at a pause and
# misses the quieter words after it. A turn ending late logs which it was.
STALL = 1.2


class BackgroundSonioxSTTService(SonioxSTTService):
    """Soniox, connecting while the call goes on.

    Pipecat holds every frame at a service until its setup is done, and Soniox connects in its
    setup (~0.55 s, measured 2026-10-20), so the greeting waited for it. The caller's sound
    meanwhile is kept and sent once it has connected.

    A turn Soniox leaves open after the caller has gone quiet is finalized after STALL seconds.
    """

    _connecting: asyncio.Task | None = None
    _early: list[bytes] | None = None  # the caller's sound while connecting
    _stall: asyncio.Task | None = None  # finalizes a turn Soniox leaves open in silence
    _words = ""  # the turn's transcript so far
    _words_at = 0.0  # when it last changed
    _stopped_at: float | None = None  # the VAD's last "stopped" in this turn

    async def setup(self, setup: FrameProcessorSetup):
        await super(SonioxSTTService, self).setup(setup)  # all but Soniox's own, which connects
        self._early = []
        self._connecting = self.create_task(self._connect(), "soniox-connect")

    async def run_stt(self, audio: bytes) -> AsyncGenerator[Frame | None, None]:
        if self._early is not None:
            if self._connecting and not self._connecting.done():
                self._early.append(audio)
                while len(self._early) > 1 and sum(map(len, self._early)) > EARLY_SECONDS * self.sample_rate * 2:
                    self._early.pop(0)
                yield None
                return
            early, self._early = self._early, None
            logger.debug(f"{self}: sending {sum(map(len, early))} bytes heard while connecting")
            for chunk in early:
                async for _ in super().run_stt(chunk):
                    pass
        async for frame in super().run_stt(audio):
            yield frame

    async def _disconnect(self):
        if self._connecting and not self._connecting.done():
            await self.cancel_task(self._connecting)
        self._cancel_stall()
        await super()._disconnect()

    async def process_frame(self, frame: Frame, direction: FrameDirection):
        await super().process_frame(frame, direction)
        if isinstance(frame, VADUserStartedSpeakingFrame):
            self._cancel_stall()
            self._stopped_at = None
        elif isinstance(frame, VADUserStoppedSpeakingFrame):
            self._cancel_stall()
            self._stopped_at = time.monotonic()
            self._stall = self.create_task(self._finalize_when_stalled(time.monotonic()), "soniox-stall")

    async def push_frame(self, frame: Frame, direction: FrameDirection = FrameDirection.DOWNSTREAM):
        await super().push_frame(frame, direction)
        if isinstance(frame, InterimTranscriptionFrame) and frame.text != self._words:
            self._words, self._words_at = frame.text, time.monotonic()
        elif isinstance(frame, TranscriptionFrame):
            now = time.monotonic()
            if self._stopped_at and now - self._stopped_at > STALL:
                logger.info(
                    f"{self}: endpoint {now - self._stopped_at:.2f} s after the VAD stopped, "
                    f"{now - self._words_at:.2f} s after the last new words"
                )
            self._words, self._stopped_at = "", None
            self._cancel_stall()

    async def _finalize_when_stalled(self, stopped_at: float):
        """Ends the turn once both the VAD and Soniox have heard nothing new for STALL seconds."""
        while (wait := max(stopped_at, self._words_at) + STALL - time.monotonic()) > 0:
            await asyncio.sleep(wait)
        if not self._user_turn_open or not self._words.strip():
            return
        if self._websocket and self._websocket.state is State.OPEN:
            logger.info(f"{self}: no endpoint {time.monotonic() - stopped_at:.2f} s after the VAD stopped, finalizing")
            await self._websocket.send(FINALIZE_MESSAGE)

    def _cancel_stall(self):
        if self._stall and not self._stall.done():
            self._stall.cancel()
        self._stall = None
