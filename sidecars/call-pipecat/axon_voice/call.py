"""One phone call: hear the other side, ask the model, speak.

The pipeline and its timings come from hotaru-call (server/call.py): Soniox decides when the
other side has finished, the local VAD notices that they started (the fastest way to stop
talking over them), a failed model request is asked once more, and a quiet line is spoken
into a limited number of times.
"""

import asyncio

from loguru import logger
from pipecat.audio.vad.silero import SileroVADAnalyzer
from pipecat.frames.frames import LLMMessagesAppendFrame, LLMRunFrame
from pipecat.pipeline.pipeline import Pipeline
from pipecat.pipeline.worker import PipelineParams, PipelineWorker
from pipecat.processors.aggregators.llm_context import LLMContext
from pipecat.processors.aggregators.llm_response_universal import (
    LLMContextAggregatorPair,
    LLMUserAggregatorParams,
)
from pipecat.services.soniox.stt import SonioxSTTService
from pipecat.transcriptions.language import Language
from pipecat.turns.user_turn_strategies import ExternalUserTurnStrategies
from pipecat.workers.runner import WorkerRunner

from axon_voice.link import Link
from axon_voice.llm import GatewayLLM
from axon_voice.stt import BackgroundSonioxSTTService
from axon_voice.transport import RATE, LinkTransport
from axon_voice.tts import BackgroundFishTTSService

ASK_AGAIN_AFTER = 1.0  # seconds before asking the model again when it failed to answer
# Fish writes at this rate (what hotaru-call runs on); the line's 8 kHz is made from it.
VOICE_RATE = 24000
# After the last words were handed to the line, before hanging up: they are still playing.
LAST_WORDS = 0.6

# Silero takes ~0.1 s to load, on the event loop at the start of a call: one is kept ready.
_spare_vad: SileroVADAnalyzer | None = None


def warm():
    """Loads what the first call would otherwise wait for."""
    global _spare_vad
    if _spare_vad is None:
        _spare_vad = SileroVADAnalyzer()


def _take_vad() -> SileroVADAnalyzer:
    global _spare_vad
    vad, _spare_vad = _spare_vad or SileroVADAnalyzer(), None
    return vad


def _languages(codes: list[str]) -> list[Language]:
    """Soniox takes plain language codes: `zh-CN` is `zh`."""
    found = []
    for code in codes:
        try:
            language = Language(code.split("-")[0].lower())
        except ValueError:
            continue
        if language not in found:
            found.append(language)
    return found


class Call:
    """A call from the plugin's `start` to its `stop` (or to the end of the connection)."""

    def __init__(self, link: Link, start: dict):
        self._link = link
        self._start = start
        self._transport = LinkTransport(link)
        self._llm = GatewayLLM(link, self._goodbye)
        self._runner = WorkerRunner(handle_sigint=False)
        self._task: asyncio.Task | None = None
        self._ending = False  # the model said goodbye, or the line went quiet for good
        self._over = False

    def begin(self):
        self._task = asyncio.create_task(self._run())

    async def heard(self, pcm: bytes):
        await self._transport.input().heard(pcm)

    def answer(self, message: dict):
        self._llm.answer(message)

    async def close(self):
        self._over = True
        if self._task and not self._task.done():
            await self._runner.cancel()
            try:
                await asyncio.wait_for(self._task, 5)
            except (TimeoutError, asyncio.CancelledError):
                self._task.cancel()

    async def _hang_up(self, after: float = 0.0):
        if after:
            await asyncio.sleep(after)
        if not self._over:
            await self._link.send({"type": "hangup"})

    async def _goodbye(self, said_something: bool):
        self._ending = True
        if not said_something:  # no last words to wait for
            await self._hang_up()

    async def _run(self):
        try:
            await self._converse()
        except asyncio.CancelledError:
            raise
        except Exception as e:  # the call cannot go on; the plugin hangs up
            logger.exception("the call failed")
            await self._link.send({"type": "error", "message": f"{type(e).__name__}: {e}"})

    async def _converse(self):
        s = self._start
        stt_cfg, tts_cfg = s["stt"], s["tts"]
        stt = BackgroundSonioxSTTService(
            api_key=stt_cfg["key"],
            **({"url": stt_cfg["url"]} if stt_cfg.get("url") else {}),
            vad_force_turn_endpoint=False,
            settings=SonioxSTTService.Settings.from_mapping(
                {"language_hints": _languages(stt_cfg.get("languages", [])), "max_endpoint_delay_ms": 1000}
            ),
        )
        tts = BackgroundFishTTSService(
            api_key=tts_cfg["key"],
            sample_rate=VOICE_RATE,
            settings=BackgroundFishTTSService.Settings.from_mapping(
                {
                    "voice": tts_cfg.get("voice") or None,
                    "model": tts_cfg.get("model") or "s2.1-pro",
                    "latency": tts_cfg.get("latency") or "balanced",
                }
            ),
        )
        if tts_cfg.get("url"):
            tts._base_url = tts_cfg["url"]
        llm = self._llm

        context = LLMContext([{"role": "system", "content": s["system"]}])
        user_aggregator, assistant_aggregator = LLMContextAggregatorPair(
            context,
            user_params=LLMUserAggregatorParams(
                vad_analyzer=_take_vad(),
                user_turn_strategies=ExternalUserTurnStrategies(),
                user_idle_timeout=float(s.get("quiet_seconds", 8)),
            ),
        )
        transport = self._transport
        pipeline = Pipeline(
            [
                transport.input(),
                stt,
                user_aggregator,
                llm,
                tts,
                transport.output(),
                assistant_aggregator,
            ]
        )
        # The pipeline's rates, not only the transport's, are what the services are told.
        rates = PipelineParams(enable_metrics=False, audio_in_sample_rate=RATE, audio_out_sample_rate=RATE)
        worker = PipelineWorker(pipeline, params=rates)
        await self._runner.add_workers(worker)

        link = self._link
        spoke = asyncio.Event()  # the other side has said something
        quiet = 0  # times in a row we spoke into a quiet line
        quiet_times = int(s.get("quiet_times", 2))

        @user_aggregator.event_handler("on_user_turn_started")
        async def on_user_turn_started(aggregator, *args):
            spoke.set()

        @user_aggregator.event_handler("on_user_turn_stopped")
        async def on_user_turn_stopped(aggregator, strategy, message):
            nonlocal quiet
            if message.content:
                quiet = 0
                await link.send({"type": "said", "who": "peer", "text": message.content})

        @assistant_aggregator.event_handler("on_assistant_turn_stopped")
        async def on_assistant_turn_stopped(aggregator, message):
            if message.content:
                await link.send({"type": "said", "who": "assistant", "text": message.content})
            if self._ending:
                await self._hang_up(LAST_WORDS)

        @user_aggregator.event_handler("on_user_turn_idle")
        async def on_user_turn_idle(aggregator):
            # Nobody has spoken for a while after our last words.
            nonlocal quiet
            if self._ending:
                return
            if quiet >= quiet_times:
                self._ending = True
                await self._hang_up()
                return
            quiet += 1
            await worker.queue_frames(
                [LLMMessagesAppendFrame([{"role": "user", "content": s["quiet"]}], run_llm=True)]
            )

        asked_again_at = -1  # the context length at the last retry: one retry per unanswered turn

        @worker.event_handler("on_pipeline_error")
        async def on_pipeline_error(worker, frame):
            # The model failed before saying anything: we would stay silent, and the other side
            # cannot tell whether to speak again. Ask once more, unless they already did.
            nonlocal asked_again_at
            if frame.processor is not llm or frame.fatal or self._over or self._ending:
                return
            at = len(context.messages)
            last = context.messages[-1] if context.messages else None
            if at == asked_again_at or (isinstance(last, dict) and last.get("role") == "assistant"):
                return
            asked_again_at = at
            await asyncio.sleep(ASK_AGAIN_AFTER)
            if len(context.messages) == at and not self._over:
                logger.warning(f"the model failed ({frame.error}); asking again")
                await worker.queue_frames([LLMRunFrame()])

        async def open_the_call():
            # A call we answered is ours to open. One we placed is opened by whoever picked up
            # ("Hello, ... speaking"); if they stay quiet, we start.
            await transport.started.wait()
            if not s.get("speaks_first"):
                try:
                    await asyncio.wait_for(spoke.wait(), float(s.get("first_wait", 3)))
                    return
                except TimeoutError:
                    pass
            await worker.queue_frames(
                [LLMMessagesAppendFrame([{"role": "user", "content": s["connected"]}], run_llm=True)]
            )

        opening = asyncio.create_task(open_the_call())
        try:
            await self._runner.run()
        finally:
            opening.cancel()
