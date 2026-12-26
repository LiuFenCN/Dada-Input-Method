package com.dadashurufa.ime.shell.libs.cropper

import android.net.Uri

data class CropImageContractOptions(
    val uri: Uri?,
    val cropImageOptions: CropImageOptions,
)
