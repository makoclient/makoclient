package eu.makoclient.oracle;

import java.lang.reflect.Field;
import java.lang.reflect.Method;

/** Private members of the client's classes. */
final class Reflection {
	private Reflection() {
	}

	static Field field(Class<?> owner, String name) throws ReflectiveOperationException {
		Field field = owner.getDeclaredField(name);
		field.setAccessible(true);
		return field;
	}

	static Method method(Class<?> owner, String name, Class<?>... arguments) throws ReflectiveOperationException {
		Method method = owner.getDeclaredMethod(name, arguments);
		method.setAccessible(true);
		return method;
	}
}
