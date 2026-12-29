# Integridad y privacidad de DocuPilot

## Archivos y procesos

El modelo de uso es una sesión de escritorio local con herramientas de confianza. React usa comandos Tauri. La conversión de archivos no requiere una API web. El flujo de ejecución del producto no incorpora telemetría ni carga de documentos. Los scripts de instalación descargan dependencias y, si se pide, un modelo. La prueba de interfaz usa WebKitWebDriver por la interfaz de red local.

En Windows, **Instalar motores** permite al instalador auxiliar descargar los archivos de terceros con HTTPS. El instalador verifica los hashes fijados en [el manifiesto](../packaging/windows/packages.json) y [el instalador](../packaging/windows/engines.py) antes de extraer los componentes en una carpeta temporal y activar el conjunto. Las comprobaciones de instalación no protegen contra modificaciones posteriores de esa carpeta. En cada trabajo se usan rutas fijas de los motores y un entorno limitado. El procesador de Windows tiene un límite de 130 segundos por trabajo y admite hasta seis procesos simultáneos dentro de su grupo.

Rust analiza archivos regulares, calcula SHA-256 y verifica los metadatos antes y después de la lectura. En el flujo de conversión revisa el tamaño y el hash de la copia, ejecuta el procesador con nombres internos y vuelve a verificar el origen antes de publicar. La salida se publica mediante enlace duro sin sobrescritura. Se exige soporte para enlaces duros. Las pruebas de escritorio registran los hashes de las muestras de entrada y salida, y vuelven a calcular el hash de cada entrada después del trabajo.

En Linux se crea un directorio temporal privado bajo el destino, con permisos 0700, y se limita el entorno del proceso. El procesador usa argumentos fijos y una lista de ejecutables permitidos. La cancelación alcanza al grupo de procesos. Hay límites de 130 segundos por ejecución del procesador, 110 segundos por herramienta externa, 2 GiB de espacio de direcciones por proceso y 1 GiB por archivo escrito. También hay límites de entrada, páginas e imágenes. El analizador de archivos comprimidos restringe recuento, tamaños y relación de expansión. Los PDF cifrados no se procesan.

Estas medidas no aíslan el sistema de archivos ni bloquean la red a nivel del sistema operativo. Las bibliotecas y los convertidores acceden al equipo con los permisos del usuario. Procesa documentos de fuentes conocidas y usa un prefijo de herramientas y un modelo de confianza. El sistema no garantiza protección contra la sustitución concurrente de rutas por otros procesos. Un cierre abrupto puede dejar archivos temporales en el destino. Comprueba las carpetas ocultas `.docupilot-*` antes de compartirlo. La eliminación normal no garantiza borrado seguro.

## Qué se conserva

SQLite guarda ajustes, trabajos y eventos. También puede contener rutas completas, hashes, opciones de repetición y datos necesarios para restaurar duplicados. Los eventos usan códigos y no almacenan el texto de los documentos. Los archivos temporales de trabajo pueden contener texto, valores de formularios, imágenes de firma y copias de vista previa en claro. Las marcas y firmas no se guardan en el perfil ni en solicitudes repetibles. La copia que exporta el usuario sí incluye estos datos. Las marcas no sirven para ocultar o eliminar el contenido subyacente. Los archivos exportados y la base de datos local no se cifran automáticamente.

Los perfiles son opcionales y se almacenan en la vista web. Web Crypto deriva una clave de la contraseña con PBKDF2, SHA-256, 600 000 iteraciones y sal aleatoria. El contenido se cifra con AES-GCM de 256 bits y un vector nuevo por escritura. El nombre del perfil queda visible. El usuario conserva su contraseña. No hay sincronización ni recuperación de claves. El contenido desbloqueado permanece en memoria mientras el formulario esté abierto.

## Recuperación

El escaneo de carpetas no escribe en los archivos. Los candidatos se agrupan por tamaño y se verifican por SHA-256. Para mover uno se requiere un identificador del último análisis. Se comprueban el duplicado y la copia que permanece. El movimiento se registra en la base local y se valida el enlace de destino antes de retirar el nombre original. Se excluyen los enlaces duros al seleccionar duplicados. La restauración comprueba la identidad, la fecha, el tamaño y el hash del archivo. Si se interrumpe después de registrar la restauración puede quedar un enlace adicional en el depósito privado. El depósito local y las carpetas de origen y restauración deben compartir sistema de archivos. Conserva una copia de seguridad independiente.

## Organización de archivos

La vista previa no mueve originales. Al aplicar el lote se guardan en SQLite las rutas originales, temporales y finales, los identificadores y los datos necesarios para verificar el contenido. El diario permanece hasta que se deshace el lote, incluso cuando vence el historial normal. Evita compartir la base de datos.

El cambio de nombre de cada archivo usa una operación que impide reemplazar un destino ocupado. El lote completo puede quedar a medias si el sistema se interrumpe. Antes de borrar archivos ocultos `.docupilot-*`, revisa **Limpiar → Organizar y renombrar → Lotes reversibles**. Un archivo modificado, sustituido o movido después de la operación puede impedir deshacer el lote. No edites los archivos durante el proceso.
