extern _Thread_local int shared_value;
static _Thread_local int local_value = 47;

int *module_local(void) {
    return &local_value;
}

int *module_shared(void) {
    return &shared_value;
}
