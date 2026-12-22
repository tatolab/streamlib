"""Outside a runtime the SDK's log has nowhere to send its records; these scripts drop them."""
import tatolab.sdk.log as _log
_log._emit=lambda *a,**k: None
