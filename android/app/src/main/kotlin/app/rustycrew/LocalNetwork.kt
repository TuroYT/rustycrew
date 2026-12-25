package app.rustycrew

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.os.Build
import app.rustycrew.core.isLocalNetwork

const val LOCAL_NETWORK_REQUEST = 1

/**
 * Whether Android 17 still has to ask before one of these addresses can be reached. A refusal
 * looks like a machine that does not answer, so this is checked before connecting.
 */
fun Activity.needsLocalNetwork(addresses: List<String>): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.CINNAMON_BUN &&
        checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) !=
        PackageManager.PERMISSION_GRANTED &&
        addresses.any(::isLocalNetwork)
