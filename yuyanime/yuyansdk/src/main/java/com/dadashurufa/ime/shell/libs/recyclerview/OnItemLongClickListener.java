package com.dadashurufa.ime.shell.libs.recyclerview;

import android.view.View;

public interface OnItemLongClickListener {

    /**
     * @param view target view.
     * @param adapterPosition position of item.
     */
    void onItemLongClick(View view, int adapterPosition);
}