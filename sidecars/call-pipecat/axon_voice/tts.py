"""Fish, connecting while the first words are being written.

From hotaru-call (server/tts.py). Pipecat holds every frame at a service until its setup is
done, and Fish connects in its setup (~0.25 s), so the first request to the chat model waited
for it. The chat model takes ~1 s to its first sentence; the first words wait for the connection.
"""

import asyncio
from collections.abc import AsyncGenerator

from pipecat.frames.frames import Frame
from pipecat.processors.frame_processor import FrameProcessorSetup
from pipecat.services.fish.tts import FishAudioTTSService


class BackgroundFishTTSService(FishAudioTTSService):
    _connecting: asyncio.Task | None = None

    async def setup(self, setup: FrameProcessorSetup):
        await super(FishAudioTTSService, self).setup(setup)  # all but Fish's own, which connects
        self._fish_sample_rate = self.sample_rate
        self._connecting = self.create_task(self._connect(), "fish-connect")

    async def run_tts(self, text: str, context_id: str) -> AsyncGenerator[Frame | None, None]:
        if self._connecting and not self._connecting.done():
            await self._connecting
        async for frame in super().run_tts(text, context_id):
            yield frame

    async def _disconnect(self):
        if self._connecting and not self._connecting.done():
            await self.cancel_task(self._connecting)
        await super()._disconnect()
